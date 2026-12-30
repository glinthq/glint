#!/usr/bin/env sh
# Installs Glint on Linux, for the person who runs it (no root):
#
#   curl -fsSL https://tryglint.dev/install.sh | sh
#
#   ~/.local/glint.app                                   the app; it updates itself in place
#   ~/.local/bin/glint                                   a link to its executable
#   ~/.local/share/applications/dev.glint.Glint.desktop  the launcher entry
#
# To remove Glint, delete those three. Run again to repair or reinstall: settings
# (~/.config/glint) and data (~/.local/share/glint) are left alone.
#
#   GLINT_DOWNLOAD_URL   another address for the archive (a mirror, a local test)
#   GLINT_INSTALL_DIR    the folder that gets glint.app (default ~/.local)
set -eu

# However the script ends. A Glint that was moved aside for a new one that never took its
# place goes back first: it lies in the folder that is removed here.
clean_up() {
    if [ -e "$work/previous" ] && [ ! -e "$app" ] && ! mv "$work/previous" "$app"; then
        echo "Glint could not be put back. It is in $work/previous: move it to $app." >&2
        return
    fi
    rm -rf "$work"
}

main() {
    system="$(uname -s)"
    machine="$(uname -m)"
    if [ "$system" != "Linux" ]; then
        echo "This script installs Glint on Linux. For macOS and Windows: https://tryglint.dev" >&2
        exit 1
    fi
    case "$machine" in
        x86_64 | amd64) ;;
        *)
            echo "Glint for Linux is built for x86_64 only so far (this machine is $machine)." >&2
            exit 1
            ;;
    esac

    # from=script: the update worker counts this download as the script's.
    url="${GLINT_DOWNLOAD_URL:-https://dl.tryglint.dev/download/linux?from=script}"
    prefix="${GLINT_INSTALL_DIR:-$HOME/.local}"
    app="$prefix/glint.app"
    bin="$HOME/.local/bin"
    applications="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
    id="dev.glint.Glint"

    mkdir -p "$prefix"
    # Beside the destination, so the last step is one rename on one disk.
    work="$(mktemp -d "$prefix/.glint-install.XXXXXX")"
    trap clean_up EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM

    echo "Downloading Glint…"
    if command -v curl >/dev/null 2>&1; then
        curl -fL --progress-bar "$url" -o "$work/glint.tar.gz"
    elif command -v wget >/dev/null 2>&1; then
        wget -q --show-progress -O "$work/glint.tar.gz" "$url"
    else
        echo "Neither curl nor wget is installed." >&2
        exit 1
    fi

    tar -xzf "$work/glint.tar.gz" -C "$work"
    if [ ! -x "$work/glint.app/bin/glint" ] || [ ! -f "$work/glint.app/release.json" ]; then
        echo "The download is not a Glint archive." >&2
        exit 1
    fi

    # A running Glint keeps its files until it quits; the next start is the new one.
    if [ -e "$app" ]; then
        mv "$app" "$work/previous"
    fi
    mv "$work/glint.app" "$app"

    mkdir -p "$bin" "$applications"
    ln -sf "$app/bin/glint" "$bin/glint"
    # The launcher entry names the executable and the icon by their full paths, so
    # it works whether or not ~/.local/bin is on the desktop session's PATH.
    sed -e "s|^Exec=glint|Exec=$app/bin/glint|" \
        -e "s|^Icon=.*|Icon=$app/share/icons/hicolor/512x512/apps/$id.png|" \
        "$app/share/applications/$id.desktop" >"$applications/$id.desktop"
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database "$applications" >/dev/null 2>&1 || true
    fi

    echo "Glint is installed in $app."
    case ":$PATH:" in
        *":$bin:"*) echo "Start it from the applications menu, or run: glint" ;;
        *)
            echo "Start it from the applications menu, or run: $bin/glint"
            echo "(add $bin to your PATH to run it as glint)"
            ;;
    esac
}

# Everything is in a function called on the last line, so a download that was cut
# short runs nothing.
main "$@"
