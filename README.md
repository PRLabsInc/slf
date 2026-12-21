<div align="center">

<img src="assets/brand/logo.svg" alt="slf" height="84">

### Your own AI, on your own Mac.

[![License](https://img.shields.io/badge/license-Apache_2.0-c026d3.svg)](LICENSE)
[![macOS 14+](https://img.shields.io/badge/macOS-14+-c026d3.svg)](#requirements)
[![Apple silicon](https://img.shields.io/badge/Apple_silicon-16_GB+-c026d3.svg)](#requirements)
[![Rust 1.100](https://img.shields.io/badge/rust-1.100-c026d3.svg)](rust-toolchain.toml)

[Download](https://slf.prlabs.si) · [What it does](#what-it-does) · [Privacy](#what-leaves-your-mac) · [Models](#models) · [Build from source](#build-from-source) · [How it is built](#how-it-is-built) · [Website](https://slf.prlabs.si)

<a href="https://slf.prlabs.si"><img src="docs/screenshots/chat.png" alt="slf answering a question about car insurance from the files on the Mac, with the four source documents listed under the answer" width="820"></a>

</div>

---

slf is a Mac app that reads your documents, mail, messages and notes, answers questions about them, keeps track of what is coming up, and writes in your voice. The model runs on the Mac. Your files, your questions and what slf learns about how you write are stored on the Mac and are not sent anywhere.

It is free. There is no account and nothing to sign up for.

## What it does

| | |
| :--- | :--- |
| **Ask your files** | Ask in plain words and get an answer with the documents behind it, one click from opening each in Finder |
| **Life** | Renewals, expiries and due dates found in your own papers, plus spending, writing habits, calendar and to-dos |
| **Library** | Every document filed by year, kind and series, and a card for each one showing exactly what slf read from it |
| **Write like you** | Drafts and replies in your voice, learned from mail and messages you sent |
| **Quick panel** | Press `⌃⌥Space` in any app to write, reply or ask without leaving what you are doing |
| **Talk to it** | Press the orb and speak. Speech is turned into text on the Mac |
| **Train your own model** | Optional LoRA fine-tuning on your writing, run on the Mac with MLX |
| **Bring any model** | Uses models you already have in Ollama, LM Studio or the Hugging Face cache, or downloads one that fits your Mac |

<table>
<tr>
<td width="50%"><img src="docs/screenshots/life.png" alt="The Life page listing eight dated items coming up in the next 90 days, each with the document it came from"></td>
<td width="50%"><img src="docs/screenshots/library.png" alt="The Library page with a chart of documents by year and filters for kind and year"></td>
</tr>
<tr>
<td width="50%"><img src="docs/screenshots/hello.png" alt="The first screen, where slf asks what it should read first"></td>
<td width="50%" align="center"><img src="docs/screenshots/panel.png" alt="The quick panel answering a question from files, with the files behind the answer" width="300"></td>
</tr>
</table>

Screenshots show a made-up person and made-up documents.

## Quickstart

### 1. Install

Download slf from [slf.prlabs.si](https://slf.prlabs.si), open the disk image and drag slf into Applications. After that it keeps itself up to date, and only installs updates signed by prlabs.

### 2. Tell it what to read

On first open slf asks what to read first: your documents, or one folder. You can add more later.

| Source | What slf reads |
| :--- | :--- |
| Folders | PDF, Word, RTF, OpenDocument, Excel, PowerPoint, EPUB, HTML, Markdown, text and CSV |
| Scans and screenshots | Text in images and scanned PDFs, read with Tesseract on the Mac |
| Mail | Emails you sent, the ones you were answering, and those waiting for a reply, from Apple Mail or another mail app's files |
| Messages | Messages you sent, the ones you were answering, and those waiting for a reply |
| Notes and Obsidian | Your Apple Notes, or an Obsidian vault |
| ChatGPT and Claude exports | Your side of the conversation from an export file |
| Voice Memos | Your recordings, turned into text on the Mac |

Unless you attach it to a chat yourself, slf never opens a file whose name or folder says password, passphrase, credentials, secrets, private key or recovery. It keeps only the file's name.

macOS asks for permission the first time slf reads Mail, Messages, Notes, Calendar or Reminders. Each one is optional.

### 3. Pick a model

slf checks the Mac's memory and recommends a model that fits. Accept it, or choose one you already have.

### 4. Ask

Ask in the app, or press `⌃⌥Space` anywhere.

| Shortcut | Action |
| :--- | :--- |
| `⌃⌥Space` | Open the quick panel from any app |
| `⌘N` | New chat |
| `⌘1` `⌘2` `⌘3` | Chat, Life, Library |
| `⌘,` | Settings |
| `⌘[` | Back |
| `Esc` | Stop the answer |

## What leaves your Mac

Nothing you show slf, and nothing you ask it, is sent to prlabs or to anyone else. There is no account, no analytics and no crash reporting.

slf does go online for these, and only these:

| When | Where | What is sent |
| :--- | :--- | :--- |
| A few times a day | prlabs update server | A request for the latest version. Nothing about you or your files |
| You download a model | Hugging Face, or your local Ollama | The name of the model |
| The first search, if llama.cpp is installed | Hugging Face | A request for the small search model |
| You turn on training or voice | GitHub and the Python package index | Requests for the pinned, hash-checked tools that run on the Mac |
| You add an OCR language | GitHub | The name of the language file |
| You paste a link in chat | That website | A request for that page |
| You add your own API key | OpenAI, Anthropic, OpenRouter or the address you enter | Your question or draft request, your name, the earlier messages in that chat, anything you attach, and the passages, facts and calendar entries slf found for it. For a draft, also the message you are answering and examples of your past messages, with what they replied to |

The last row is off unless you add a key in Settings. A key is stored in the macOS Keychain. Going through your documents to note the facts in them always happens with a model on the Mac, never an outside service. Ollama's cloud models are not offered.

What slf read and learned is kept in `~/Library/Application Support/slf`. Turn off a source and slf deletes what it read from it, facts included. The voice model keeps what it learned until the next training, and your own chats stay until you delete them. Delete the folder and everything is gone. Models you downloaded stay in the Hugging Face or Ollama folders, and an API key stays in the Keychain until you remove it.

## Models

slf runs a model on the Mac with MLX, Ollama or llama.cpp, whichever you have or choose.

| Where the model comes from | How slf uses it |
| :--- | :--- |
| Recommended for your Mac | Downloaded from Hugging Face when you accept it |
| Ollama | Models you have pulled show up in the picker |
| LM Studio and the Hugging Face cache | Text models already on disk are found and listed |
| A Hugging Face name you type | Downloaded and added |
| Your own API key | Optional. Sends questions to that provider instead of the Mac |

Search uses SQLite full-text search together with a small embedding model, also on the Mac.

## Requirements

- A Mac with Apple silicon and 16 GB of memory or more
- macOS 14 or later

## Build from source

You need the Xcode command line tools and [rustup](https://rustup.rs). The Rust version is pinned in `rust-toolchain.toml` and installs itself on the first build.

```bash
git clone https://github.com/PRLabsInc/slf.git
cd slf
cargo run --release
```

To build the app bundle and disk image:

```bash
tools/package.sh
```

This writes `dist/slf.app` and `dist/slf-0.1.0.dmg`. The first run also runs `tools/build_ocr.sh`, which needs `cmake` and downloads and builds Tesseract and its language data into `vendor/ocr`. The app is signed ad hoc unless you set `SLF_SIGN_ID` to your own signing identity.

A copy you build yourself does not update itself.

| Command | What it does |
| :--- | :--- |
| `cargo build --release` | Build the app binary |
| `cargo test` | Run the tests. The OCR tests need `tools/build_ocr.sh` first, and the training tests need the training tools the app installs |
| `tools/build_ocr.sh` | Build Tesseract and fetch language data |
| `tools/package.sh` | Build `dist/slf.app` and the disk image |

Set `SLF_DATA` to a folder to run against a separate data folder instead of your own.

## How it is built

slf is one Rust program. The window is drawn with [GPUI](https://www.gpui.rs). Data is in SQLite. Apple frameworks do the PDF, speech, calendar and contacts work.

| Path | What is there |
| :--- | :--- |
| `src/ui.rs`, `src/ui/` | The window: chat, Life, Library, settings, first run and the quick panel |
| `src/sources.rs`, `src/files.rs`, `src/office.rs`, `src/mail.rs`, `src/messages.rs`, `src/obsidian.rs`, `src/writing.rs` | Reading folders, documents, mail, messages, notes and exports |
| `src/ocr.rs` | Text from scans and screenshots |
| `src/fts.rs`, `src/search.rs`, `src/embed.rs` | Full-text and embedding search |
| `src/reader.rs`, `src/catalog.rs`, `src/rollup.rs`, `src/days.rs`, `src/spend.rs`, `src/insights.rs` | What slf learns from each document, and the Life and Library pages built from it |
| `src/chat.rs`, `src/models.rs`, `src/llama.rs`, `src/ollama.rs` | Talking to the model |
| `src/voice.rs`, `src/reply.rs`, `src/profile.rs` | Writing in your voice |
| `src/speech.rs`, `src/memos.rs` | Speech to text |
| `src/train.rs`, `tools/train_server.py` | Training and running MLX models |
| `src/update.rs` | Signed self-update |
| `tools/` | Packaging and the OCR build |
| `website/` | The site at slf.prlabs.si |

## Contributing

Issues and pull requests are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md). To report a security problem, see [SECURITY.md](SECURITY.md).

## License

slf is licensed under the [Apache License 2.0](LICENSE). Third-party material is listed in [NOTICE](NOTICE). The slf name and logo are trademarks of prlabs, Inc.

Made by [prlabs, Inc.](https://prlabs.si)
