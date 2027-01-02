<div align="center">

<img src="src-tauri/icons/128x128@2x.png" width="96" alt="">

# ScreenVault

**Take screenshots, keep them in one place, and find them again by what is in them.**

Fast, free and private, for Windows. No account, nothing is uploaded.

[![Download for Windows](https://img.shields.io/badge/%E2%AC%87_Download_for_Windows-0078D4?style=for-the-badge&logo=windows&logoColor=white)](https://github.com/yazidha09/ScreenVault/releases/latest)&nbsp;&nbsp;[![Visit the website](https://img.shields.io/badge/%F0%9F%8C%90_Visit_the_website-7c8cff?style=for-the-badge)](https://yazidha09.github.io/ScreenVault/)

[![Downloads](https://img.shields.io/endpoint?url=https%3A%2F%2Fraw.githubusercontent.com%2Fyazidha09%2FScreenVault%2Fbadges%2Fdownloads.json)](https://github.com/yazidha09/ScreenVault/releases)

[Website](https://yazidha09.github.io/ScreenVault/) · [Before you install](#before-you-install) · [First steps](#first-steps) · [Questions](#questions) · [Privacy](PRIVACY.md) · [Full guide](docs/GUIDE.md)

<img src="docs/images/demo.gif" width="820" alt="Typing “red car” finds the screenshot of a red car, although no text in it says so">

</div>

## What it does

| | |
|---|---|
| **Fast and smooth** | The capture screen opens in about 0.04 seconds; the Windows snipping tool took 0.5 on the same laptop. Searching 100,000 screenshots by their text takes about 0.01 seconds. |
| **Finds screenshots by their text** | Type a word you remember, such as a name, a price or an error message. Typing mistakes are fine. |
| **Finds pictures by what they show** | Search for `red car` or `forest at night`, even if there is no text in the picture. Optional, see below. |
| **Pins and pastes** | A screenshot stays pinned in the corner until you close it. `Alt+Shift+P` pastes one of your latest screenshots into any program. |
| **Takes screenshots quickly** | Press one key, drag over what you want, let go. Or press it twice for the whole screen at once, or mark several parts in one go. It can take over your Print Screen key. |
| **Draws and blurs** | Arrows, boxes, text and numbers. Hide private parts before the picture is even saved. |
| **Hides private info in one click** | Finds e-mail addresses, phone numbers, card and bank numbers and passwords in a screenshot and blurs them. |
| **Makes screenshots pretty** | A colored background, rounded corners and a shadow, ready to post. |
| **Makes PDFs** | Select screenshots and turn them into one PDF, a picture per page. |
| **Locks private screenshots away** | The vault keeps ID cards, bank details and private chats encrypted with your own password, out of search and the gallery. |
| **Copies tables** | Rows and columns out of a picture, pasted into Excel or Google Sheets as real cells. |
| **Helps you clean up** | Suggests old codes, copies, missing files and forgotten screenshots. Nothing goes without your OK. |
| **Searches inside PDFs** | Scanned ones too: every page is read like a screenshot, and a search shows the page it found. Optional. |
| **Records the screen** | As a video with the computer's sound and your voice if you like, or as a GIF, and trims it afterwards. Click a window to record only it, even when it moves. |
| **Makes step guides** | Every click becomes a numbered screenshot with what was clicked, all in one picture to send to someone. |
| **Waits for you** | A timer gives you time to open a menu before the screenshot. |
| **Captures long pages** | Scrolls by itself and makes one long picture. |
| **Takes screenshots from your phone** | Scan a QR code, choose screenshots on the phone, and they arrive over your Wi-Fi. No app, no account, no cloud. |
| **Measures** | A ruler on the capture screen measures distances in pixels. |
| **Takes you back to the page** | A screenshot of a browser remembers the page, and its Go there button opens it again. Links in pictures are clickable right where they are. |
| **Copies text out of pictures** | In English, French, Arabic, Russian, Chinese and more. And opens links, e-mail addresses and QR codes it finds in them. |
| **Speaks French** | The whole app, if you like, and search that does not mind accents. |
| **Stays out of the way** | Uses about 3 MB of memory while it waits next to the clock. |

<table>
<tr>
<td width="50%"><img src="docs/images/library.png" alt="All screenshots, sorted by day"><br>Everything in one place</td>
<td width="50%"><img src="docs/images/capture.png" alt="Selecting a part of the screen"><br>Drag over what you want</td>
</tr>
<tr>
<td><img src="docs/images/editor.png" alt="Arrows, boxes, text and blur on a screenshot"><br>Point at things, hide what is private</td>
<td><img src="docs/images/actions.png" alt="Phone number, link and e-mail address found in a screenshot"><br>Links, numbers and addresses, ready to use</td>
</tr>
</table>

## See it in action

**Find a screenshot by what is written in it, even with typos.** "wifi pasword", "tokio" and "cookeis" still find the
right picture.

<img src="docs/images/search.gif" width="820" alt="Typing wifi pasword, tokio and cookeis finds the Wi-Fi note, the flight to Tokyo and the cookie recipe">

**Several parts in one go.** Hold Ctrl and drag over each message, press Enter, and keep them as one picture.

<img src="docs/images/several-parts.gif" width="820" alt="Three chat messages marked with Ctrl and saved as one picture">

**A whole page that scrolls.** Pick "Scrolling page", click the page, and ScreenVault scrolls it and saves it as one
long picture.

<img src="docs/images/scrolling-page.gif" width="820" alt="A long web page scrolled through and saved as one long picture">

## Before you install

**You need**

- Windows 11, or Windows 10 version 2004 or newer (64-bit). ScreenVault has been tested on Windows 11 only so far.
- About 70 MB of free space, plus room for your screenshots.
- No administrator password, and no account.

**How to install**

1. Open the [download page](https://github.com/yazidha09/ScreenVault/releases/latest) and, under **Assets**, click the file that ends in **`-setup.exe`**.
2. Open the downloaded file.
3. Windows may show a blue window saying **“Windows protected your PC”**. Click **More info**, then **Run anyway**.
4. Follow the steps. ScreenVault starts and shows you around.

**Portable instead:** take the file that ends in **`-portable.zip`**, unpack it anywhere, a USB drive too, and open
ScreenVault.exe. Nothing is installed: everything stays in its Data folder. Its `portable.txt` explains the rest.

> **Why does Windows warn me?** Windows shows this for every new program whose maker has not paid for a signing
> certificate. It does not mean that something bad was found. Only continue if you downloaded the file from
> **github.com/yazidha09/ScreenVault**. To be completely sure, compare its fingerprint with the one on the download
> page. In PowerShell: `Get-FileHash "$HOME\Downloads\ScreenVault_0.9.3_x64-setup.exe"`

This is an early version. It works well on the computers it has been tested on, but you may find problems others have
not. Please [tell me about them](https://github.com/yazidha09/ScreenVault/issues/new?template=bug_report.yml).

## First steps

The welcome tour shows you this when you start ScreenVault for the first time:

1. Press **Print Screen** (also called **PrtSc** or **Impr écran**), or `Alt` + `Shift` + `S`.
2. Drag over the part of the screen you want, and let go.
3. Later, open ScreenVault and type a word from the picture.

The most useful keys:

| Keys | What happens |
|---|---|
| `Print Screen` or `Alt` `Shift` `S` | Take a screenshot |
| `Ctrl` `Print Screen`, or `Print Screen` twice | Save the whole screen at once |
| `Ctrl` + drag, while capturing | Mark several parts, then `Enter` to save them as one picture or separately |
| `Alt` `Shift` `E` | Take one and draw on it, or blur parts of it |
| `Alt` `Shift` `T` | Copy the text in a part of the screen |
| `Alt` `Shift` `D` | Capture a long page that scrolls |
| `Alt` `Shift` `V` | Record the screen. Any of these keys stops the recording |
| `Alt` `Shift` `F` | Find a screenshot without opening the window |
| `Alt` `Shift` `P` | Paste one of your latest screenshots into the program you are in |

All of them can be changed under Settings. The [full guide](docs/GUIDE.md) explains everything else.

**Finding pictures by what they show** needs one download of 208 MB. Turn it on under **Settings → Text and pictures**.
It works best in English.

## Questions

**Is it really free?** Yes, completely. The code is open, so anyone can check what it does.

**Can anyone see my screenshots?** No. They never leave your computer. The [privacy page](PRIVACY.md) explains it in plain words.

**Where are my screenshots?** In the folder `ScreenVault` in your user folder, as normal picture files. You can open them
with any program.

**I closed the window. Is it still running?** Yes, next to the clock, so that the keys keep working. Right-click its icon
and choose **Quit** to stop it.

**Print Screen still opens the Windows tool.** Turn on **Settings → General → Use Print Screen**. ScreenVault has to be
running.

**How do I update?** From 0.8.2 on, ScreenVault tells you when there is a new version, shows what is new in it, and
installs it if you say yes.
Older versions: quit ScreenVault, then download and run the newest setup file. Your screenshots and settings stay.

**Does it go online?** Your pictures and searches never leave your computer. ScreenVault only looks for updates on
GitHub (can be switched off), and goes online when you press a button for it. In the Task Manager you will also see
"WebView2" processes while the window is open: that is the part of Windows that draws the window. The
[privacy page](PRIVACY.md) explains all of it.

**How do I remove it?** Windows Settings → Apps → ScreenVault → Uninstall. Your screenshots stay in their folder. Delete
the folder yourself if you no longer want them.

## Something does not work?

[Report a problem](https://github.com/yazidha09/ScreenVault/issues/new?template=bug_report.yml) or
[suggest something](https://github.com/yazidha09/ScreenVault/issues/new?template=idea.yml). Please check that the
pictures you attach show nothing private: everyone can see them there.

If you like ScreenVault, a ⭐ at the top of this page helps others to find it. Thank you!

## For developers

Rust, [Tauri 2](https://tauri.app), SQLite and React. Needs [Rust](https://rustup.rs), Node 20 or newer and the Visual
Studio C++ Build Tools.

```sh
npm install
npm run tauri dev        # run with live reload
npm run tauri build      # installer, in <target>/release/bundle/nsis
cargo test --workspace
```

Set `SCREENVAULT_DATA` to a folder to run against a separate library. `src-tauri/runtime` holds Microsoft's ONNX Runtime
1.32 (from its NuGet package) and the Visual C++ files it needs; they are only loaded for picture search.

[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) explains how it works, with measurements and known limits.
[CHANGELOG.md](CHANGELOG.md) lists what is new.

[MIT License](LICENSE). ScreenVault uses the work of many others, see [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt).
