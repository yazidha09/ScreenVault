# Privacy

**Your screenshots stay on your computer.** ScreenVault has no account, no server, no tracking and no ads. I, the maker,
cannot see your pictures, what you search for, or that you use ScreenVault at all.

*Applies to ScreenVault 0.9.3. Last changed on 2 January 2027.*

## What is kept, and where

Everything is in the folder `ScreenVault` in your user folder (for example `C:\Users\Anna\ScreenVault`):

| What | Why |
|---|---|
| Your screenshots and recordings | As normal files that you can open, copy and delete yourself |
| The text found in them, and the title of the window they show | So that you can search for them |
| Small previews | So that the gallery opens quickly |
| Names, tags, collections, favorites and your settings | Because you chose them |

If you turn on picture search, a description of each picture in numbers is kept there, too. The model that makes it is in
`AppData\Local\com.screenvault.desktop`, together with the files Windows needs to draw the window.

If you turn on searching inside PDFs, the text of their pages is kept there as well. The PDFs themselves stay where they
are.

The portable ScreenVault keeps all of this, the model and the window files included, in the `Data` folder next to it
instead, and nothing in your user folder or in `AppData`.

These files are **not encrypted**, except what you put in the vault.

**The vault.** Screenshots you move there are encrypted with AES-256-GCM, using what Windows itself provides, with a key
that only your password opens (PBKDF2-SHA256, 600,000 rounds). Their names, text, tags and pictures are all encrypted,
in the `Vault` folder next to the library. ScreenVault's own readable copy is overwritten and removed once the
encrypted one has been checked; originals in your own folders are only deleted if you say so. While the vault is open,
its key is in memory only, and it is forgotten after 5 minutes without use or when the window closes. Nobody, including
me, can open the vault without your password, and there is no way to recover it. Anyone who can use your Windows account can open them, like your other documents.

If you move the folder into OneDrive, Dropbox or a similar service, that service uploads it. ScreenVault warns you before
you choose such a folder.

## When ScreenVault goes online

Your pictures, their text and your searches are never sent anywhere. ScreenVault itself connects to the internet only for
these things:

- **Looking for updates:** when the window opens, at most once a day, ScreenVault asks GitHub whether there is a newer
  version. GitHub sees your internet address, as every website does, and counts that its small `latest.json` file was
  downloaded. I can see only that total number. No name, number or anything else that identifies you or your computer is
  sent. If there is a new version, ScreenVault asks you first, and installs it only if it carries my signature. You can
  switch this off under Settings, Help and privacy, and still look by hand with "Check now".
- **Adding a reading language:** when you press "Add" under Settings, Text and pictures, Windows itself downloads that
  language from Windows Update, after asking you. ScreenVault sends nothing.
- **Download for picture search:** gets 208 MB from huggingface.co, once, when you press the button. Like every website, it
  sees your internet address.
- **Opening a link, e-mail address or phone number** found in a picture: opens your browser, e-mail or phone program.
- **“Star on GitHub”, “Report a problem”, “Suggest something” and the privacy page:** open GitHub in your browser. For a
  problem report, the versions of ScreenVault and Windows are filled in. You see them and decide whether to send them.

Without internet, everything else works as usual.

**The web page of a browser screenshot.** When you capture a window of Chrome, Edge, Brave, Firefox, Opera or Vivaldi,
ScreenVault reads the address in its address bar once, the way screen readers do, and keeps it with the screenshot for
the Go there button. Nothing else of the browser is read. Settings, Capture, "Remember the web page" turns this off.

**Screenshots from and to your phone.** While the "From your phone" or "Send to your phone" window is open,
ScreenVault answers on your home network at an address with a random secret in it, the one in the QR code. Only
pictures sent there are taken, and only into your library. The page offers only the screenshots you chose to send,
never others, and never anything in the vault. Nothing passes through the internet. The page closes with the window,
or after 15 minutes without use. Your network carries the pictures as it carries everything else on it, so use it on a
network you trust.

## What it does not do

- It does not watch what you type or copy. The clipboard is read only when you press Paste, or when you use the Windows
  snipping tool through ScreenVault.
- One exception, only while a screen recording runs with "Show keyboard shortcuts" on: ScreenVault looks at which keys
  are held to draw shortcuts such as Ctrl + C into the video. Letters, digits and signs typed on their own are ignored,
  so what you type never appears, and nothing is kept apart from what the video shows. Settings, Screen recording
  turns it off.
- Another exception, when Print Screen is ScreenVault's key and a window that runs as administrator is in front: Windows
  then copies the screen to the clipboard instead of telling ScreenVault about the key. ScreenVault checks only whether
  the clipboard holds a picture the size of the screen that no program put there, never what it shows, and then opens
  its capture screen.
- It never uses the camera. It uses the microphone only if you turn on "Record your microphone" in Settings, Screen
  recording, and then only while a video is being recorded; ScreenVault's recording panel and Windows' taskbar both
  show a microphone meanwhile. Your voice goes into that video on this computer and nowhere else. Screen recordings also
  contain the sound your computer plays; this can be turned off.
- It does not take screenshots by itself. While you make a step guide, each click takes one, until you press Save guide
  or Discard. To write "Click “Save”" under a step, ScreenVault reads the name of what was clicked, the way screen
  readers do. Only the names of clicked buttons and the like go into the guide, never what you type.
- It sends no reports about how you use it, and none when it crashes.

## What I do not control

Windows draws ScreenVault's window with **Microsoft WebView2**, the engine of the Edge browser, which is part of Windows.

- While the window is open, you see it in the Task Manager as "WebView2 Manager", with helpers such as "WebView2 GPU
  Process" and "WebView2 Utility: Network Service". Every program that uses WebView2 has them. The "Network Service" also
  loads ScreenVault's own pages from your computer; its name does not mean that anything is sent.
- When the window opens, WebView2 itself connects to Microsoft, for its own purposes. ScreenVault does not tell it to,
  and nothing of yours is part of it. No setting that I know of prevents it.
- ScreenVault's pages cannot reach the internet: they are only allowed to load from your own computer, and every
  internet address is blocked for them.
- About a minute after you close the window, all these WebView2 processes end. ScreenVault then keeps running in the tray
  with a few megabytes of memory and without WebView2.

Microsoft explains what WebView2 sends in the [WebView2 documentation](https://learn.microsoft.com/microsoft-edge/webview2/concepts/data-privacy).
If you want to stop that completely, a firewall rule for `msedgewebview2.exe` does it, but it affects every program that
uses WebView2.

## Removing everything

1. Uninstall ScreenVault in the Windows settings.
2. Delete the folder `ScreenVault` in your user folder. **This deletes your screenshots.**
3. Delete the folder `com.screenvault.desktop` in `AppData\Local`.

The portable ScreenVault: quit it, turn off "Start with Windows" if you turned it on, and delete its folder.

## Questions

Please [open an issue](https://github.com/yazidha09/ScreenVault/issues). Everyone can read what is written there, so do
not include anything private.
