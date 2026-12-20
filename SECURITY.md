# Security policy

## Reporting a vulnerability

Please report security problems privately, not in a public issue.

Use GitHub's private reporting: open the repository's **Security** tab and choose **Report a vulnerability**. Include what you found, how to reproduce it, and which version and operating system you used.

You can expect a first reply within a week. Once a fix is released, the report is published as a security advisory with credit to you, unless you prefer otherwise.

## Supported versions

Only the latest release receives fixes.

## What matters most for this project

Claude Usage Meter is designed to make no network requests and never touch credentials. Reports of anything that breaks those promises are especially welcome, along with:

- ways the status line hook, the prompt hook or their installers could run something the user did not intend
- anything recorded about sessions beyond what the README lists, or recorded while the setting is off
- anything kept from Codex's session logs beyond the usage figures, or Codex's logs read while ChatGPT usage is off
- CPU, GPU, memory or network readings taken while their switches are off, or saved anywhere
- ways another local program or a crafted file could make the app misbehave
- problems in the release pipeline that could let a tampered installer be published

## Checking a download

Every release is built by GitHub Actions from its tagged source.

- `SHA256SUMS.txt` in each release lists the checksum of every installer.
- Build provenance can be checked with the GitHub CLI:

  ```sh
  gh attestation verify <downloaded file> --repo harmeetjaipur/claudeusagemeter
  ```

Installers are not code-signed, so download them only from this repository's Releases page.
