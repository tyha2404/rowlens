# Security

## Reporting a vulnerability

Please report it privately with
[GitHub's private vulnerability reporting](https://github.com/tyha2404/rowlens/security/advisories/new),
not in a public issue. Include the Rowlens version, your operating system and
the steps to reproduce it. Never send real credentials.

Fixes go into the latest release; older versions are not patched.

## How Rowlens handles your data

- **Secrets.** Passwords, SSH passphrases and API keys are stored in
  `secrets.enc` in the config folder, encrypted with AES-GCM. The key is
  derived from a key file in the same folder and this computer's machine id.
  This protects a copied or backed-up config folder. It does not protect
  against someone who can already run programs as your user on your computer.
  The OS keychain is not used.
- **Network.** Rowlens connects to the databases and SSH hosts you configure.
  On startup it asks `api.github.com` for the latest release (turn it off in
  Settings → Updates). There is no telemetry.
- **AI assistant.** Off by default. When you turn it on, your question, the
  schema and the statement open in the console go to the provider you chose,
  with your own API key. Query results are never sent. Turn the schema and the
  statement off in Settings → AI Assistant.
- **Updates.** Downloads must match the release's `SHA256SUMS` before anything
  is replaced.
