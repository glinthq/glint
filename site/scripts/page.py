"""A page of tryglint.dev as a visitor reads it, and the headers every page comes with. The live check, the word to
the search engines and the site's tests read pages with it. A page's <script> elements are set apart, since
Next.js's inline scripts repeat its strings.
"""

import html.parser

CSP = (
    "default-src 'none'; script-src 'self' 'nonce-{nonce}' 'strict-dynamic'; style-src 'self'; "
    "img-src 'self'; font-src 'self'; connect-src 'self' https://cloudflareinsights.com; "
    "base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
)
SECURITY = {
    "x-content-type-options": "nosniff",
    "referrer-policy": "strict-origin-when-cross-origin",
    "permissions-policy": "camera=(), microphone=(), geolocation=()",
    "strict-transport-security": "max-age=31536000",
}
UA = {
    "mac": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 "
           "Safari/605.1.15",
    "windows": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 "
               "Safari/537.36",
    "linux": "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36",
    "iphone": "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148",
    "android": "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 Chrome/131 Mobile Safari/537.36",
    "none": "",
}

VOID = {"area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"}


class Node:
    def __init__(self, tag, attrs, parent):
        self.tag = tag
        self.attrs = attrs
        self.parent = parent
        self.children = []

    def classes(self):
        return (self.attrs.get("class") or "").split()

    def walk(self):
        for child in self.children:
            if isinstance(child, Node):
                yield child
                yield from child.walk()

    def find_all(self, test):
        """What `test` holds for: a tag's name, a class with its dot, an id with its #, or a function."""
        if isinstance(test, str):
            name = test
            if name[0] == ".":
                def test(node): return name[1:] in node.classes()
            elif name[0] == "#":
                def test(node): return node.attrs.get("id") == name[1:]
            else:
                def test(node): return node.tag == name
        return [node for node in self.walk() if test(node)]

    def find(self, test):
        found = self.find_all(test)
        return found[0] if found else None

    def text(self, between=""):
        """The text without scripts, its spaces as a browser draws them; `between` stands at every element's edge."""
        parts = []

        def add(node):
            for child in node.children:
                if not isinstance(child, Node):
                    parts.append(child)
                elif child.tag not in ("script", "style"):
                    parts.append(between)
                    add(child)
                    parts.append(between)

        add(self)
        return " ".join("".join(parts).split())

    def ancestors(self):
        node = self.parent
        while node is not None:
            yield node
            node = node.parent


class Page(Node):
    """A page as a tree, and apart from it its scripts and its comments."""

    def __init__(self, text):
        super().__init__("#document", {}, None)
        self.scripts = []
        self.comments = []
        reader = Reader(self)
        reader.feed(text)
        reader.close()

    def head(self):
        """The page's title, and its meta tags by name or property."""
        head = self.find("head")
        return head.find("title").text(), {n.attrs.get("property") or n.attrs.get("name"): n.attrs.get("content")
                                           for n in head.find_all("meta")}


class Reader(html.parser.HTMLParser):
    def __init__(self, page):
        super().__init__(convert_charrefs=True)
        self.page = page
        self.stack = [page]

    def handle_starttag(self, tag, attrs):
        node = Node(tag, dict(attrs), self.stack[-1])
        self.stack[-1].children.append(node)
        if tag == "script":
            self.page.scripts.append(node)
        if tag not in VOID:
            self.stack.append(node)

    def handle_startendtag(self, tag, attrs):
        self.handle_starttag(tag, attrs)
        if tag not in VOID:
            self.stack.pop()

    def handle_endtag(self, tag):
        for i in range(len(self.stack) - 1, 0, -1):
            if self.stack[i].tag == tag:
                del self.stack[i:]
                return

    def handle_data(self, data):
        self.stack[-1].children.append(data)

    def handle_comment(self, data):
        self.page.comments.append(data)
