// The commands the pages and their Markdown copies give, each with its key in the stats' `copy` event.
import { ORIGIN } from "./addresses.ts";

export type Command = { text: string; name: string };

export const INSTALL_ON_LINUX: Command = { text: `curl -fsSL ${ORIGIN}/install.sh | sh`, name: "linux-install" };
export const UNQUARANTINE: Command = { text: "xattr -dr com.apple.quarantine /Applications/Glint.app", name: "xattr" };

/** The checksum of the downloaded disk image. */
export function macChecksum(file: string): Command {
  return { text: `shasum -a 256 ~/Downloads/${file}`, name: "shasum" };
}

/** The checksum of the downloaded archive, in its own folder. */
export function linuxChecksum(file: string): Command {
  return { text: `sha256sum ${file}`, name: "sha256sum" };
}

/** The checksum of the downloaded installer: Get-FileHash gives SHA-256 unless told otherwise. */
export function windowsChecksum(file: string): Command {
  return { text: `Get-FileHash $HOME\\Downloads\\${file}`, name: "get-filehash" };
}
