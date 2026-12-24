# Changelog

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
