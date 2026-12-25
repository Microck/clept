# Security

Clept sees everything you copy, so please report security problems in private: open the repository's **Security** tab and choose **Report a vulnerability**. Do not open a public issue.

Say which version and operating system you use, what an attacker needs, and how to repeat it. Never send your real history, `settings.txt` or key. Made-up clips are enough.

One person maintains Clept. Fixes go into the newest version only.

## What Clept protects against

- Someone with a copy of your files, or another ordinary user of the same computer, reading the saved history. It is encrypted with XChaCha20-Poly1305, and the key stays in your system credential store (Windows Credential Manager, macOS Login Keychain, or Linux Secret Service).
- Keeping copies that their program marked as private.

## What it cannot protect against

- A program that already runs as you. It can read the clipboard and the key, as it can with any clipboard tool.
- A copy that contains a password but has no mark.
