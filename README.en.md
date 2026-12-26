<div align="center">

<img src="./bin/client/assets/icons/128.png" width="96" height="96" alt="oShell icon">

# oShell

**Your own shell tool**

Save your frequently used connections and sync your data across devices using your own server. Your data stays secure and under your control.

[中文](./README.md)/[English](#oshell)

[Download and Installation](#download-and-installation) · [Getting Started](#getting-started) · [Report an Issue](https://github.com/safemoc/oShell/issues)

</div>

---

### What can you do with oShell?

- **Host library** — Organize SSH connections using groups, tags, favorites, and recently used hosts.
- **Terminal** — Open multiple local and SSH sessions in tabs within a single window.
- **File Manager** — Browse local files on the left and remote files on the right. Upload and download individual files over SFTP, with protection against overwriting files of the same name.
- **Command library** — Try typing `docker image ` (including the trailing space). When suggestions appear, use ↑ / ↓ to navigate them. Press Tab to complete the command without executing it.
- **SQL Manager** — Supports PostgreSQL, MySQL, and SQLite. Connections are read-only by default, and query history is stored locally.

## Download and Installation

Visit [GitHub Releases](https://github.com/safemoc/oShell/releases) to find a desktop installer for your operating system. **If you cannot find an installer for your platform, a downloadable version for that platform is currently unavailable.** You can also [build a package from source](#building-packages-from-source). The source code archives are provided for building the application yourself.

| Operating system | Package format |
| --- | --- |
| Windows | `.exe` |
| macOS | `.dmg` |
| Debian / Ubuntu | `.deb` |

On Debian / Ubuntu, the application appears in the app menu as `oShell`, and its APT package name is `o-shell`. Close all oShell windows before running `sudo apt remove o-shell`. This removes the release version's local data and keyring credentials. If the uninstaller reports that the keyring is unavailable, sign in as the indicated user, unlock the keyring, and try again.

> SSH connections require the system's OpenSSH client. Available monitoring metrics vary by operating system and connection method. Remote SFTP on Windows uses a separate SSH session and is still awaiting testing on a physical Windows machine.

## Getting Started

1. **Add a host.** Open oShell and go to **Host library → New host**. Enter the address, port, and username, or paste an existing `ssh` command, click **Fill**, and review the populated fields.
2. **Connect to the host.** Click **Connect** on the host card. On your first connection, compare the displayed host fingerprint with one obtained from a trusted source before accepting it.
3. **Start working.** A terminal tab opens once the connection is established. Click **Show monitor** to view system metrics, or click **+** in the tab bar to open a local terminal.

Under **Settings → General**, you can customize the light or dark theme, accent color, font, font size, and line height. Font-related changes take effect after restarting oShell.

## Where is your data stored?

Host configurations are stored locally, and SSH passwords you choose to save are stored in your operating system's credential store. You can use oShell without setting up a sync server.

By default, `cargo run` uses a separate set of development data. Installed versions and `cargo run --release` continue to use your existing data. The first launch in debug mode does not copy your existing hosts, settings, or credentials.

| Linux default paths | Directory |
| --- | --- |
| Host library, SQL workspaces, and logs | `~/.local/share/oShell/` |
| Appearance settings and sync server address | `~/.config/oShell/` |

If you have customized `XDG_DATA_HOME` or `XDG_CONFIG_HOME`, the corresponding directories follow those settings. On every platform, oShell distinguishes between environments using Rust's `debug_assertions`. Saved SSH passwords and AI API keys are also stored separately. SSH private keys you select manually and external databases continue to reference their original files or services.

Uninstalling the Debian / Ubuntu package removes the host library, SQL data, settings, logs, temporary files, SSH credentials, and AI API keys. When launched after installation, the application records any custom XDG data paths. Normal upgrades preserve your data.

If you have your own server, go to **Settings → Cloud sync** to verify the connection, manually upload or restore all portable data, or enable auto-sync. The scope covers the host library, credentials, system settings, command library, notes, and SQL connection profiles; the server only stores the client-encrypted snapshot. Manual verification does not save the passphrase; enabling auto-sync stores it in the system keyring.

## Report an Issue

If you encounter a problem, visit [GitHub Issues](https://github.com/safemoc/oShell/issues) and include your operating system, oShell version, steps to reproduce the issue, and any messages you see. Redact host addresses and credentials before sharing screenshots or logs.

## Building Packages from Source

Install Rust (including Cargo) and your operating system's C/C++ build tools. On the repository page, select **Code → Download ZIP**, extract the archive, and open a terminal in the project root directory. You can also clone the repository with Git.

```sh
cargo build --release --locked -p oShell
```

Once the build finishes, you can run `target/release/oShell` directly, or `target/release/oShell.exe` on Windows. Creating an installer is optional if you only plan to use oShell on your own computer. To create an installer, first install the packaging tool.

```sh
cargo install cargo-packager --locked
```

Run the following command from the project root on the operating system you are packaging for. On Windows, you can run it directly in PowerShell or CMD.

```text
cargo run --locked -p oshell-packaging
```

This command compiles the release version and generates a package for the current operating system in `dist/`. Windows produces an NSIS `.exe` installer, macOS produces a `.dmg`, and Debian / Ubuntu uses `dpkg-deb` to produce a `.deb` package. Building from source does not automatically publish the resulting packages to GitHub Releases.

## Complete Uninstallation

- **Debian / Ubuntu** — Use the system package manager to uninstall the release package. When upgrading, install the new package directly without uninstalling the existing one first.
- **Windows** — After installing with the newer installer, you can uninstall oShell from **Settings → Apps → Installed apps**. A normal uninstallation removes the current user's release configuration, databases, logs, and credentials. Upgrades using the same installer family preserve your data.
- **macOS** — Quit oShell, then run `"/Applications/oShell.app/Contents/MacOS/oShell" --uninstall` in your terminal. If the application is installed in your personal Applications directory, use `~/Applications` at the beginning of the path (keep `~` outside the quotes). Dragging the app to the Trash leaves its data and keyring credentials behind.

A complete uninstallation preserves debug data and any external private keys you selected yourself. Native installation, upgrade, and reinstallation testing on Windows and macOS is still pending.

## Deploying a Sync Service on Your Own Server

> **Current capabilities** — Use **Settings → Cloud sync** to verify the connection, manually upload or restore snapshots, and enable auto-sync. Snapshots are encrypted on the client and cover six portable data categories: the host library (including remarks, groups, tags, and jump host relationships), credentials (passwords, passphrases, managed private keys, and external private-key path metadata), system settings (appearance, fonts, terminal, window, renderer, and UI; terminal highlights, background, shortcuts, and host-local ordering stay on the local device), the command library, notes, and SQL connection profiles (excluding execution history). This first version replaces the whole snapshot: if both sides changed different content, auto-sync pauses and you must choose a direction in Cloud sync settings. Restore never propagates or overwrites local runtime state, `known_hosts`, or SQL execution history.

The following example uses a Linux server with systemd enabled. Download the source code to the server, build it from the project root, and initialize the service using the regular user account that will run it.

Start the matching release executable directly. If `sync.env` exists in the current directory, it is loaded; on the first interactive run, the service asks for the listen IP (default `127.0.0.1`), port (default `9797`), data directory and hidden passphrase with confirmation, saves the configuration, and starts listening. Subsequent starts reuse the configuration. Existing deployments that pass authentication through environment variables still take precedence. Use `oshell-server --config /path/to/sync.env` to specify the configuration path, or `oshell-server setup /path/to/sync.env` to configure without starting. Missing configuration in an unattended terminal fails immediately. Preserve the original configuration with an existing database.

```sh
cargo build --release --locked -p oshell-server
srv="$HOME/.local/share/oShell-server"
install -d -m 700 "$srv"
install -m 755 target/release/oshell-server "$srv/oshell-server"
"$srv/oshell-server" setup "$srv/sync.env"
mkdir -p "$HOME/.config/systemd/user"
```

The `setup` command asks you to configure networking, the data directory and a passphrase of your choice twice. The legacy authentication-only `provision` command remains available. There is no minimum length or strength requirement, but the passphrase must not be empty, must not contain control characters, and must be at most 512 UTF-8 bytes. The command generates an Argon2id authentication configuration with a random salt and a sync instance ID, without storing the plaintext passphrase or overwriting an existing file. Keep the configuration and passphrase private, and never commit `sync.env` to Git.

Save the following content as `~/.config/systemd/user/oshell-sync.service`. Create the directory first if necessary.

```ini
[Unit]
Description=oShell Sync

[Service]
WorkingDirectory=%h/.local/share/oShell-server
ExecStart=%h/.local/share/oShell-server/oshell-server --config %h/.local/share/oShell-server/sync.env
Restart=on-failure

[Install]
WantedBy=default.target
```

```sh
systemctl --user daemon-reload
systemctl --user enable --now oshell-sync
systemctl --user status oshell-sync
```

If you want the service to continue running after logging out, ask your server administrator to enable lingering for the service account (`loginctl enable-linger <username>`).

By default, the service listens on `127.0.0.1:9797` and stores snapshots in the working directory specified above. The optional `OSHELL_SYNC_MAX_CIPHERTEXT` lowers the per-snapshot ciphertext limit; the default is 64 MiB (67108864 bytes) and the allowed range is 1024–67108864 bytes. The server advertises this limit during the authentication handshake, and the client uses the smaller of the server limit and the protocol limit. The reverse proxy's request-body limit and timeouts should be at least the configured snapshot limit. Within the same protocol version, upgrade by replacing the executable and keeping `sync.env` and the SQLite database. If `sync.env` came from the old OPAQUE version, run `provision` again to generate a new configuration (move the new file into place instead of overwriting and losing the backup). The sync storage instance then changes, so clients must confirm the initial sync direction again. Older clients receive a protocol-version mismatch and cannot write to the new snapshot. Before upgrading, keep a device with the complete data and verify the old snapshot; after upgrading, upload the new snapshot from that device. If an existing reverse proxy still uses the old port, explicitly set `OSHELL_SYNC_BIND=127.0.0.1:8787` in `sync.env` or update the proxy configuration to use the new port.

### Direct HTTP Connection

In `~/.local/share/oShell-server/sync.env`, keep the `OSHELL_SYNC_PROTOCOL_VERSION`, `OSHELL_SYNC_KDF`, `OSHELL_SYNC_AUTH_SALT`, `OSHELL_SYNC_VERIFIER`, and `OSHELL_SYNC_SYNC_INSTANCE_ID` entries generated by `provision`, remove the old `OSHELL_SYNC_OPAQUE_*` and unneeded proxy entries, and set the listening address once. For example, replace the IP address below with the actual address of your server's private network or VPN interface.

```ini
OSHELL_SYNC_BIND=192.168.1.10:9797
```

To listen on all IPv4 interfaces, use `OSHELL_SYNC_BIND=0.0.0.0:9797`. Restrict access using security groups and firewall rules first. Snapshots are encrypted on the client, and both uploads and downloads require session authentication. HTTP still exposes connection metadata and can be disrupted, so use it only on a trusted private network, VPN, or through an SSH tunnel. Avoid unencrypted connections over the public internet. Build the desktop client and sync server from the same source version.

```sh
systemctl --user restart oshell-sync
systemctl --user status oshell-sync --no-pager
```

In the desktop app, open **Settings → Cloud sync**, enter `http://192.168.1.10:9797` (replace it with the server IP accessible from your client), enter your passphrase, and click **Verify connection**. Use the server's reachable IP address instead of `0.0.0.0`. The sync server has no administration interface.

### Optional HTTPS Reverse Proxy

Keep the default loopback binding, add `OSHELL_SYNC_TRUST_PROXY=127.0.0.1` to `sync.env`, and restart the service. Configure the following route in an Nginx HTTPS site hosted on the same machine.

```nginx
location / {
    client_max_body_size 100m;
    proxy_read_timeout 120s;
    proxy_send_timeout 120s;
    proxy_pass http://127.0.0.1:9797;
    proxy_set_header X-OShell-Client-IP $remote_addr;
}
```

The proxy must overwrite this client IP header to prevent it from accepting a value supplied by a visitor. A snapshot is at most 64 MiB, and after Base64 encoding the request is about 86 MiB, so allow a correspondingly large request body and sufficient read/write timeouts in the reverse proxy. Once HTTPS is configured, open **Settings → Cloud sync** in the desktop app, enter an address such as `https://sync.example.com`, enter the passphrase you set earlier, and click **Verify connection**. Manual verification does not save the passphrase; only enabling auto-sync stores it in the system keyring. Verification leaves your local data intact.
