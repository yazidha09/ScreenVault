# Changelog

## 0.9.3

- Timer: "Screenshot with timer" under Capture (or in the tray menu), or D on the capture screen. A small countdown
  gives you 3 seconds (or 5 or 10, in Settings, Capture) to open a menu, then the capture screen opens with the menu
  still there. Esc cancels.
- Step guides: "Make a step guide" under Capture, in the tray menu, or Alt+Shift+G. Every click takes a screenshot with a
  numbered ring where you clicked and a line such as "Click “Save”", with the program's name. Save guide puts all the
  steps into one long picture, ready to send to someone who needs to do the same. A click by mistake? Undo step takes
  it back. Nothing you type is noted.
- Make a PDF of a step guide and each step gets a page of its own, turned sideways when the step is wide. Other long
  pictures, such as scrolling pages, are now cut between lines of text rather than through them.
- Record your microphone, for tutorials: Settings, Screen recording. Off unless you turn it on, and used only while a
  video is recorded, and the recording panel shows a microphone meanwhile. Your voice and the computer's sound go into
  the same video.
- Record a window: when recording, click a window instead of dragging an area. The recording follows it when you move
  it or change its size, and shows it even where other windows cover it. Closing the window ends the recording and
  keeps it.

## 0.9.2

- Laser pointer in drawing mode (L): lines that fade away by themselves a second later, for pointing at things on a
  call or in a recording.
- Zoom in drawing mode (Z): the screen around the pointer, larger. Move the pointer to look around, use the wheel to
  zoom in or out, click or press Z to go back. S takes a screenshot of the zoomed view.
- Send to your phone: select screenshots, then More, Send to your phone (or the menu of one screenshot). Scan the code,
  and the phone shows them with a Save button, over your Wi-Fi only, like the other way round.
- Recordings show clicks (a ring where you click) and keyboard shortcuts (such as Ctrl + C, at the bottom). Only
  shortcuts appear, never what you type. Both are in the recording only, not on your screen, and can be turned off in
  Settings, Screen recording.
- Hide private info no longer misses a line that only another language on your PC can read, such as the card
  number on a receipt.

## 0.9.1

- Draw on the screen, live: press Alt+Shift+W (or pick "Draw on the screen" under Capture, or in the tray menu) and
  draw over anything with a pen, a marker, arrows and boxes while everything keeps moving underneath. Press S to
  take a screenshot with your drawing in it; Space gives the mouse back to your programs without losing the drawing;
  Ctrl+Z undoes, Esc ends it. The little toolbar never shows up in screenshots or recordings.
- Screenshots from your phone are one click away: "From your phone" in the sidebar. Its window now guides you step by
  step, ticks off each step as it happens (your phone is connected, screenshots received), and helps when nothing
  happens on the phone.
- The bar for selected screenshots fits again: Export, Make a PDF and Move to the vault are under its More button,
  so Delete and the close button are no longer cut off.
- "New screenshots, show them" appears at the top of the gallery instead of over the Date and Type buttons.

## 0.9.0

- Go there: a screenshot of Chrome, Edge, Brave, Firefox, Opera or Vivaldi remembers the page it shows, and its
  preview has a "Go there" button that opens that page again. The address is read once from the browser's address bar
  when you capture, and stays on your computer. Settings, Capture, "Remember the web page" turns it off.
- Links in pictures are clickable: web addresses in a screenshot are underlined right where they are, in the preview
  and at full size. Click one to open it.
- Screenshots from your phone, over your Wi-Fi: Import, "From your phone…" shows a QR code. Scan it with the phone's
  camera, choose screenshots on the page that opens, and they arrive in your library. No app on the phone, no account,
  nothing through the internet. The page exists only while the window is open, only on your home network, and only
  for whoever scanned the code.
- A fresh look: colorful icons in the sidebar, a livelier capture button, cards that lift, a soft glow of color
  behind the panels, rounder dialogs.
- 15 themes, picked from a gallery of small previews in Settings, Appearance: new are Ocean, Forest, Sunset, Grape,
  Arctic, Rose, Sand, High contrast, and Silver and Graphite, calm greys and blue in the manner of macOS. Each comes
  with its own accent color, which can still be changed.
- Make it yours: corners sharp, soft or round; compact, normal or roomy spacing; a standard or geometric font; the
  background glow and the animations on or off.
- A ruler on the capture screen: press M, then drag to measure a distance in pixels. Shift keeps the line straight, C
  copies the length, M goes back to capturing.

## 0.8.9

- Print Screen works right after restarting the computer. ScreenVault used to give the key back to the Windows tool
  whenever it ended, also when Windows shut down, so until it had started again at sign-in, the key opened the
  Windows tool. When it starts with Windows, it now keeps the key over a restart. Quitting it still gives it back.

## 0.8.8

- The vault: a locked place for ID cards, bank details, passwords and private chats. Screenshots moved there are
  encrypted with a password of your own (AES-256, with what Windows provides) and leave search, the gallery and the
  paste picker until you take them out. It locks itself after 5 minutes and when the window closes. Select
  screenshots, then "Vault…", or "Move to the vault" in the preview. Backups take it along, still locked. Forget the
  password and nobody can open it.
- Copy a table: rows and columns out of a picture, pasted into Excel or Google Sheets as real cells. "Copy as table"
  in the preview, or "Copy table" on the capture bar (key X) for a part of the screen.
- Clean up: suggestions of screenshots you may no longer need: copies of the same file, old login and verification
  codes, files that are gone, large recordings, and old screenshots you never organized. Nothing goes until you
  select it and confirm; favorites and organized screenshots are never suggested.
- Trim videos and GIFs: choose where they start and end. The part you keep is saved as a new copy, exactly cut; the
  original stays.

## 0.8.7

- Portable ScreenVault: a zip to unpack anywhere, a USB drive too, with nothing to install. Everything stays in its
  Data folder: your screenshots, their library and your settings. Moved to another folder or drive letter, it finds
  its screenshots again. It does not start with Windows or take the Print Screen key unless you ask, and when there is
  a new version, it shows what is new and where to download it.
- Search inside PDFs: Settings, General, Automatic import, "Search inside PDFs". The PDFs in your watched folders join
  the library, scanned ones too, and every page is read like a screenshot. They stay where they are. A search shows
  the page it found, and the preview opens on that page, with the other pages to leaf through and a button to open the
  PDF in your PDF reader. A PDF you import yourself is read even with the switch off. Up to 300 pages per PDF.
- Print Screen works over windows that run as administrator, such as Task Manager or installers. Windows keeps that
  one key from ScreenVault there and copies the whole screen to the clipboard instead; ScreenVault now notices that
  copy and opens its capture screen anyway. Its other shortcuts already worked there.

## 0.8.6

- Search with dates: write "yesterday", "last week", "march", "december 15", "since monday" or in French "hier",
  "la semaine dernière", "le 15 décembre", "il y a 3 jours" with the words you look for. The date becomes a filter,
  shown as a chip; its cross searches the word as a word instead. Words in quotes are never taken as dates.
- Print Screen works right after taking it over from Windows: Windows sometimes needs a few seconds to let go of the
  key, and ScreenVault now keeps asking until it has it.
- Shortcuts work after starting the computer: right after signing in, Windows sometimes refuses them for a moment,
  and ScreenVault now asks again instead of showing "could not be set up" until it is restarted.

## 0.8.5

- Pins: after a screenshot, a small picture of it stays in the corner of the screen, above everything, until you close
  it. Click it to open the screenshot in ScreenVault, drag it anywhere, turn the mouse wheel to make it larger. Any
  screenshot can be pinned from the library too. Settings, Capture, "Then show" chooses a pin, a card or nothing;
  "Open it in ScreenVault" is gone.
- Paste a screenshot: `Alt+Shift+P` shows your 10 latest screenshots next to the pointer, over any program. Click one,
  or press 1 to 0, and it is pasted where you were. Shift only copies it.
- Copy smaller: a lighter copy of a screenshot, for chats and e-mail, at most 1600 pixels wide and often several times
  lighter. The screenshot itself stays as it is. In the preview, under the "…" button.
- ScreenVault in French: choose under Settings, General, or it follows Windows. The capture screen, the pins and the
  tray menu too.
- Searching in French: accents no longer count as typing mistakes, and picture search understands everyday French
  words ("voiture rouge", "plage", "coucher de soleil").
- Text in other alphabets: Settings, Text and pictures, "Add a language" teaches Windows to read Arabic, Russian,
  Chinese, Japanese, Greek, French accents and more (Windows asks for permission, and downloads it once). Every line
  is then read in the language that makes the most sense of it.

## 0.8.4

- Several parts in one capture: hold Ctrl and drag over each part, press Enter, and save them as one picture (one
  under the other) or as separate screenshots. Useful for keeping messages as proof.
- The whole screen at once: press the screenshot key twice, or Ctrl+Print Screen to save the screen with nothing
  shown first. Also in the capture menu, and the key can be changed under Settings, Shortcuts.
- Hide private info: one button in the editor blurs e-mail addresses, phone numbers, card and bank account numbers,
  network addresses, passwords and keys. Each blur can still be moved or removed before saving.
- Make it pretty: a colored background, space, rounded corners and a shadow around a screenshot, for sharing.
- PDF: select screenshots and save them as one PDF file, a picture per page, on A4, Letter or pages as large as
  each picture.
- What's new: when an update is offered, a window lists what it brings, also from versions you skipped. After the
  update, ScreenVault shows the list once more.

## 0.8.3

- A new look: the sidebar, your screenshots and the preview are rounded panels, and the title bar takes the
  color of the theme. Search sits in the middle of the top bar. The editor looks the same way.
- Pictures fade in, cards lift under the pointer, and selected screenshots get a clear round tick.
- Settings are grouped in cards. Menus, dialogs and messages open more smoothly.
- The ScreenVault logo in the sidebar takes your accent color.

## 0.8.2

- GIFs are much smaller. One that gets larger than 10 MB is made again to fit, right after you stop. Choose 10, 25
  or 50 MB under Settings, General. If you quit meanwhile, the recording is kept as it was.
- Videos have a size setting: small files, normal or best quality. Normal takes a third less space than before.
- Updates: when its window opens, ScreenVault looks on GitHub for a newer version, at most once a day, and asks
  whether to install it. Every update is signed and checked before it is installed. Can be switched off under
  Settings, Help and privacy.

## 0.8.1

The first public version.

- Screenshots of an area, a window or the whole screen, with one key. Takes over Print Screen if you like.
- A library that finds screenshots by the text in them, forgiving typing mistakes.
- Optional search by what pictures show. Runs on your computer, after one download.
- Arrows, boxes, text, numbers, blur and crop, before a screenshot is saved or later.
- Long scrolling pages as one picture. Screen recording as video or GIF.
- Links, e-mail addresses, phone numbers and QR codes from pictures.
- Collections, tags, favorites, saved searches, rules, duplicates and backup.
- A welcome tour. Five themes, and every shortcut can be changed.

Known limits: tested on Windows 11 only so far. The installer is not signed, so Windows shows a warning. See
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#known-limits) for the details.
