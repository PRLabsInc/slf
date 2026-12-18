# Contributing

Thanks for helping with slf.

## Before you start

For anything larger than a small fix, open an issue first and describe what you want to change. It saves you from building something that does not fit.

Security and privacy problems do not belong in issues. See [SECURITY.md](SECURITY.md).

## Working on the code

You need a Mac with Apple silicon, the Xcode command line tools and [rustup](https://rustup.rs).

```bash
cargo build --release
cargo test
```

Set `SLF_DATA` to an empty folder while you work, so a development build never touches your own slf data.

- Nothing a person shows slf may leave the Mac unless they chose it. A change that adds a network call says so in the pull request and updates the table in `README.md`.
- Tests and screenshots use made-up people and documents, never real ones.
- Tests must be deterministic.
- Use maintained libraries for parsing, cryptography and file formats instead of writing your own.
- The code has no comments. Names carry the meaning. Keep it that way.
- Words in the app are plain and short. Say what happened and what the person can do.

## Pull requests

Keep a pull request to one change, and explain what it does and how you checked it. Some tests need the OCR build (`tools/build_ocr.sh`) or the training tools the app installs, so say which tests you ran.

By contributing, you agree that your contribution is licensed under the Apache License 2.0, the license of this project.
