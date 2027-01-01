"""Headless Chrome over the DevTools protocol, with Python's standard library alone.

The site's tests look at the pages and work them with it (test_look.py, test_motion.py), and
shots.py takes the screenshots the look is judged by.

    with Chrome() as chrome:
        tab = chrome.tab(width=1440, height=900, scheme="dark", javascript=False)
        tab.go("http://127.0.0.1:3000/")
        tab.eval("document.title")
"""

import base64
import json
import os
import shutil
import socket
import struct
import subprocess
import tempfile
import time

CANDIDATES = [
    os.environ.get("CHROME", ""),
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Chromium.app/Contents/MacOS/Chromium",
    shutil.which("google-chrome") or "",
    shutil.which("chromium") or "",
    shutil.which("chromium-browser") or "",
]


# React's hook for its developer tools, standing in for them: React calls
# onPostCommitFiberRoot after it has run a commit's effects, so once it has been called
# the page is hydrated and its islands listen (LookMemory saves a pick only from then).
# A page's JavaScript runs after this script, so React finds it as it starts.
REACT_HOOK = """
(() => {
  window.__reactEffects = 0;
  window.__REACT_DEVTOOLS_GLOBAL_HOOK__ = {
    supportsFiber: true,
    renderers: new Map(),
    inject(renderer) { this.renderers.set(1, renderer); return 1; },
    onCommitFiberRoot() {},
    onCommitFiberUnmount() {},
    onPostCommitFiberRoot() { window.__reactEffects += 1; },
  };
})();
"""

# How long a DevTools command may go unanswered, and how long a page's event (its load)
# may take, before they count as hung: guards, not windows.
SOCKET_TIMEOUT = 60
EVENT_GUARD = 60

# How long a page may take to hydrate before it counts as hung (not a window: the wait
# ends when React has run the page's effects).
HYDRATE_GUARD = 60

# The keys the tests press, with the numbers Chrome knows them by.
KEYS = {"Backspace": 8, "Enter": 13, "Escape": 27, "Tab": 9, "ArrowLeft": 37, "ArrowUp": 38, "ArrowRight": 39,
        "ArrowDown": 40, "Home": 36, "End": 35}


def find_chrome():
    for path in CANDIDATES:
        if path and os.path.exists(path):
            return path
    return None


class Socket:
    """A WebSocket client: enough of RFC 6455 for the DevTools protocol."""

    def __init__(self, url):
        rest = url.split("://", 1)[1]
        hostport, path = rest.split("/", 1)
        host, port = hostport.split(":")
        self.sock = socket.create_connection((host, int(port)), timeout=SOCKET_TIMEOUT)
        key = base64.b64encode(os.urandom(16)).decode()
        self.sock.sendall(
            (f"GET /{path} HTTP/1.1\r\nHost: {hostport}\r\nUpgrade: websocket\r\n"
             f"Connection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n").encode()
        )
        head = b""
        while b"\r\n\r\n" not in head:
            chunk = self.sock.recv(1)
            if not chunk:
                raise ConnectionError("no handshake")
            head += chunk
        if b" 101 " not in head.split(b"\r\n", 1)[0]:
            raise ConnectionError(head.decode(errors="replace"))

    def send(self, text):
        data = text.encode()
        header = bytearray([0x81])
        if len(data) < 126:
            header.append(0x80 | len(data))
        elif len(data) < 65536:
            header.append(0x80 | 126)
            header += struct.pack(">H", len(data))
        else:
            header.append(0x80 | 127)
            header += struct.pack(">Q", len(data))
        mask = os.urandom(4)
        self.sock.sendall(bytes(header) + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(data)))

    def _exact(self, n):
        out = b""
        while len(out) < n:
            chunk = self.sock.recv(n - len(out))
            if not chunk:
                raise ConnectionError("closed")
            out += chunk
        return out

    def recv(self):
        message = b""
        while True:
            b0, b1 = self._exact(2)
            length = b1 & 0x7F
            if length == 126:
                length = struct.unpack(">H", self._exact(2))[0]
            elif length == 127:
                length = struct.unpack(">Q", self._exact(8))[0]
            payload = self._exact(length)
            opcode = b0 & 0x0F
            if opcode == 0x9:  # ping
                continue
            message += payload
            if b0 & 0x80:
                return message.decode()

    def close(self):
        self.sock.close()


class Session:
    """One conversation in the DevTools protocol: with the browser, or with a tab."""

    def __init__(self, chrome, path):
        # So that a socket that Chrome closed can say what became of Chrome.
        self.chrome = chrome
        self.ws = Socket(f"ws://127.0.0.1:{chrome.port}{path}")
        self.next_id = 0
        self.events = []

    def _recv(self):
        try:
            return self.ws.recv()
        except ConnectionError as error:
            raise ConnectionError(f"{error}: {self.chrome.state()}") from error

    def send(self, method, **params):
        self.next_id += 1
        my = self.next_id
        self.ws.send(json.dumps({"id": my, "method": method, "params": params}))
        while True:
            message = json.loads(self._recv())
            if message.get("id") == my:
                if "error" in message:
                    raise RuntimeError(f"{method}: {message['error']}")
                return message.get("result", {})
            self.events.append(message)

    def wait_for(self, method, timeout=EVENT_GUARD):
        """The next event `method` from the page, whenever it comes; a TimeoutError only
        after `timeout` seconds, a guard against a hang."""
        deadline = time.time() + timeout
        try:
            while time.time() < deadline:
                for i, event in enumerate(self.events):
                    if event.get("method") == method:
                        return self.events.pop(i)
                self.ws.sock.settimeout(max(0.1, deadline - time.time()))
                try:
                    self.events.append(json.loads(self._recv()))
                except socket.timeout:
                    break
        finally:
            # Back to the socket's own timeout: what was left of this wait would
            # otherwise be every later command's.
            self.ws.sock.settimeout(SOCKET_TIMEOUT)
        raise TimeoutError(method)

    def close(self):
        self.ws.close()


class Tab(Session):
    def __init__(self, chrome, target):
        super().__init__(chrome, f"/devtools/page/{target}")
        self.target = target
        # Whether the page holds its animations between awaited looks (test_motion.py).
        self.held = False

    def leave(self):
        """Closes the page itself, not only the conversation with it (`close`): Chrome then drops its process. For a
        test that opens dozens of pages one after another."""
        self.chrome.browser.send("Target.closeTarget", targetId=self.target)
        self.close()

    def go(self, url, settle=0.3, hydrated=False):
        """Opens `url` and waits for its load event, then `settle` seconds. With `hydrated`,
        it then waits until React has hydrated the page and run its effects (a tab of
        `Chrome.tab` with JavaScript on), whenever that is: a click before that is lost."""
        self.events.clear()
        self.send("Page.navigate", url=url)
        self.wait_for("Page.loadEventFired")
        if hydrated:
            self.wait_hydrated()
        time.sleep(settle)

    def wait_hydrated(self):
        started = time.monotonic()
        # A page of the catalog also waits for the script that its island brings.
        while not self.eval("(window.__reactEffects || 0) > 0 && !document.querySelector('.x-room:not([data-ready])')"):
            if time.monotonic() - started > HYDRATE_GUARD:
                raise TimeoutError(f"the page did not hydrate in {HYDRATE_GUARD} s")
            time.sleep(0.05)

    def eval(self, expression, wait=False):
        if self.held and wait:
            expression = f"whilePlaying(() => ({expression}))"
        result = self.send("Runtime.evaluate", expression=expression, returnByValue=True, awaitPromise=wait)
        if "exceptionDetails" in result:
            raise RuntimeError(result["exceptionDetails"])
        return result["result"].get("value")

    def click(self, selector, scroll=True, touch=False):
        """Presses the middle of an element, which it scrolls to first unless the test has."""
        box = self.eval(
            f"(() => {{ const e = document.querySelector({json.dumps(selector)});"
            f" if ({json.dumps(scroll)}) e.scrollIntoView({{block: 'center'}});"
            " const r = e.getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; })()"
        )
        if touch:
            self.send("Emulation.setTouchEmulationEnabled", enabled=True)
            for kind, points in (("touchStart", [{"x": box[0], "y": box[1]}]), ("touchEnd", [])):
                self.send("Input.dispatchTouchEvent", type=kind, touchPoints=points)
            return
        for kind in ("mousePressed", "mouseReleased"):
            self.send("Input.dispatchMouseEvent", type=kind, x=box[0], y=box[1], button="left", clickCount=1)

    def press(self, key):
        self.send("Input.dispatchKeyEvent", type="keyDown", key=key, code=key, windowsVirtualKeyCode=KEYS[key],
                  text="\r" if key == "Enter" else "")
        self.send("Input.dispatchKeyEvent", type="keyUp", key=key, code=key, windowsVirtualKeyCode=KEYS[key])

    def media(self, **features):
        """What the page is told of the visitor's wishes: `prefers_reduced_motion="reduce"` …"""
        self.send("Emulation.setEmulatedMedia",
                  features=[{"name": name.replace("_", "-"), "value": value} for name, value in features.items()])

    def size(self, width, height):
        self.send("Emulation.setDeviceMetricsOverride", width=width, height=height,
                  deviceScaleFactor=1, mobile=width < 600)

    def screenshot(self, path, full=True):
        if full:
            metrics = self.send("Page.getLayoutMetrics")
            height = int(metrics["cssContentSize"]["height"])
            width = int(metrics["cssLayoutViewport"]["clientWidth"])
            self.size(width, height)
            time.sleep(0.8)
        data = self.send("Page.captureScreenshot", format="png", captureBeyondViewport=True)["data"]
        with open(path, "wb") as f:
            f.write(base64.b64decode(data))


class Window:
    """A place of their own for some tabs: what they store no other tab sees, and it goes with them."""

    def __init__(self, chrome):
        self.chrome = chrome
        self.context = chrome.browser.send("Target.createBrowserContext")["browserContextId"]
        self.tabs = []

    def tab(self, **options):
        tab = self.chrome.tab(context=self.context, **options)
        self.tabs.append(tab)
        return tab

    def close(self):
        for tab in self.tabs:
            tab.close()
        self.chrome.browser.send("Target.disposeBrowserContext", browserContextId=self.context)


# How long Chrome may take to start before the start counts as hung. Not a window the
# start must fit in: a start ends when Chrome writes its port or exits, and on a busy
# machine (a load of 200, memory short) that can take far longer than the second it
# takes alone.
START_GUARD = 120


class Chrome:
    def __init__(self, *flags):
        binary = find_chrome()
        if not binary:
            raise FileNotFoundError("no Chrome: set CHROME to its path")
        self.browser = None
        self.tabs = []
        self.closed = False
        self.process = None
        self.log = None
        self.profile = tempfile.mkdtemp(prefix="glint-site-chrome-")
        # What Chrome says, kept outside the profile it writes: a failure says why.
        self.log_path = self.profile + ".log"
        try:
            self.log = open(self.log_path, "wb")
            self.process = subprocess.Popen(
                [binary, "--headless=new", "--remote-debugging-port=0", f"--user-data-dir={self.profile}",
                 "--no-first-run", "--no-default-browser-check", "--disable-gpu", "--hide-scrollbars",
                 "--disable-extensions", "--disable-background-networking", *flags, "about:blank"],
                stdout=self.log, stderr=subprocess.STDOUT,
            )
            self.port, path = self._wait_for_port()
            self.browser = Session(self, path)
        except BaseException:
            self.close()
            raise

    def _wait_for_port(self):
        """The port and the browser's path, which Chrome writes into its profile once it listens, or an
        error that says what Chrome did instead: it exited, or it did neither in START_GUARD."""
        port_file = os.path.join(self.profile, "DevToolsActivePort")
        started = time.monotonic()
        while True:
            try:
                with open(port_file) as f:
                    lines = f.read().split("\n")
            except OSError:
                lines = []
            if len(lines) >= 2 and lines[0].strip().isdigit() and "/devtools/browser/" in lines[1]:
                return int(lines[0]), lines[1].strip()
            if self.process.poll() is not None:
                raise RuntimeError(f"Chrome did not start: {self.state()}")
            if time.monotonic() - started > START_GUARD:
                raise TimeoutError(f"Chrome did not start in {START_GUARD} s: {self.state()}")
            time.sleep(0.1)

    def state(self):
        """Whether Chrome runs, how it ended if not, and the end of what it said."""
        code = self.process.poll()
        if code is None:
            how = "Chrome is running"
        elif code < 0:
            how = f"Chrome was ended by signal {-code}"
        else:
            how = f"Chrome exited with {code}"
        try:
            with open(self.log_path, "rb") as f:
                said = f.read()[-2000:].decode(errors="replace").strip()
        except OSError:
            said = ""
        return f"{how}; it said: {said or '(nothing)'}"

    def tab(self, width=1440, height=900, scheme="light", javascript=True, motion="reduce",
            user_agent=None, platform=None, cookies=None, origin=None, context=None):
        # In a window of its own: Chrome draws no frame of a tab that stands behind another.
        place = {"browserContextId": context} if context else {}
        target = self.browser.send("Target.createTarget", url="about:blank", newWindow=True, **place)["targetId"]
        tab = Tab(self, target)
        self.tabs.append(tab)
        tab.send("Page.enable")
        tab.send("Network.enable")
        if javascript:
            tab.send("Page.addScriptToEvaluateOnNewDocument", source=REACT_HOOK)
        tab.size(width, height)
        slower = float(os.environ.get("GLINT_SITE_SLOWER", "1"))
        if slower > 1:
            tab.send("Emulation.setCPUThrottlingRate", rate=slower)
        tab.send("Emulation.setEmulatedMedia", features=[
            {"name": "prefers-color-scheme", "value": scheme},
            {"name": "prefers-reduced-motion", "value": motion},
        ])
        if not javascript:
            tab.send("Emulation.setScriptExecutionDisabled", value=True)
        headers = {}
        if platform:
            headers["Sec-CH-UA-Platform"] = f'"{platform}"'
        if headers:
            tab.send("Network.setExtraHTTPHeaders", headers=headers)
        if user_agent:
            tab.send("Network.setUserAgentOverride", userAgent=user_agent)
        for name, value in (cookies or {}).items():
            tab.send("Network.setCookie", name=name, value=value, url=origin, path="/")
        return tab

    def close(self):
        """Ends Chrome and removes its profile; a second call does nothing."""
        if self.closed:
            return
        self.closed = True
        for session in [*self.tabs, *filter(None, [self.browser])]:
            try:
                session.close()
            except OSError:
                pass
        if self.process is not None:
            self.process.terminate()
            try:
                self.process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()
        if self.log is not None:
            self.log.close()
        shutil.rmtree(self.profile, ignore_errors=True)
        try:
            os.remove(self.log_path)
        except OSError:
            pass

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()
