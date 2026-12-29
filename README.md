# KaizeNotch

A pomodoro timer and habit tracker that sits in a small pill at the top of your screen.
Hover the pill to open it, tap an activity to start, tick off habits, and open a report of your week.

*Kaizen* (改善) means small steady improvement: 1% better every day.

KaizeNotch is the Windows version of [StudyNotch](https://github.com/nickaqmal02/ApexAgent) (which lives
in the MacBook notch). Both keep the same files, so a data folder can move between them.

## Install on Windows

**Scoop**

```
Set-ExecutionPolicy -ExecutionPolicy RemoteSigned -Scope CurrentUser

Invoke-RestMethod -Uri https://get.scoop.sh | Invoke-Expression


scoop bucket add nickaqmal02 https://github.com/nickaqmal02/scoop-bucket
scoop install kaizenotch
```

**Installer:** download `KaizeNotch_<version>_x64-setup.exe` (or the `.msi`) from the
[latest release](https://github.com/nickaqmal02/KaizeNotch/releases/latest) and run it.

The app is not code-signed yet, so Windows SmartScreen may say "Windows protected your PC".
Choose **More info → Run anyway**. Check the file against `SHA256SUMS.txt` in the release if you want to be sure.

It needs Windows 10 or 11. The installer fetches Microsoft's WebView2 runtime if it is missing
(Windows 11 already has it).

## Use it

| Do this | What happens |
|---|---|
| Hover the pill | It grows into the panel, like the MacBook notch |
| Hold the dots at the left end of the pill and move the mouse | Drag it anywhere without opening the panel; it stays there next time. Dropped near the top edge it docks there and hangs from the edge; elsewhere it floats. Resting the mouse on the dots never opens the panel; anywhere else on the pill opens it after a moment. The same dots at the top left of the open panel, and the empty space beside the tabs, move it too. Double-click the dots to put it back at the top centre |
| Tap a tile | A pomodoro starts, and the pill shows the activity in one oval and the clock in another (orange near the end, red in the last minute, blue on a break, grey with a pause sign while paused). Activities with choices ask first (Pray → Asar) |
| Hover a tile, then ✓ | "I already did it": logs the habit without running the timer |
| Hover a tile, then the pencil | Change the name, length, break, tab, choices, or habit / time only. **Delete…** asks before it removes anything |
| The pictures at the top | The tabs; the open one shows its name. More than fit: scroll them with the mouse wheel |
| **+** beside the tabs | Add your own category. **×** on an open one of yours removes it, after asking |
| **Report** (bottom of the panel) | Open your report in the browser |
| **⋯** (bottom right of the panel) | Everything else: **Prayer times**, **Share**, **People**, **Start with Windows**, **Check for updates** and **Quit KaizeNotch** |
| Tray icon | The same: Open My Report, Share My Report on the Web, Start with Windows, Quit. **Transparent** switches the see-through background on or off |

When a newer version is out, the bottom of the panel shows a green **Update ↗** button and the
pill carries a small green arrow. **⋯ → Check for updates** shows your version and checks at any time. To update:
with Scoop, quit KaizeNotch (**⋯ → Quit KaizeNotch**) and run `scoop update` then `scoop update kaizenotch`; otherwise
download and run the new installer. Opening KaizeNotch twice keeps the one already running.

The four built-in tabs are Academic, Health, Soul and Personal. Academic activities share one
"Study" habit; every other activity is its own habit unless you turn that off.

## The report

**Report** at the bottom of the panel opens your report in the browser: Habits, Summary, Activities and
Sessions. At the top right of the page you can choose how it looks; your browser remembers the choice.

- **Style**: **Kaizen** (glass cards and colour), **Notion** (a clean page with a cover, like a Notion workspace)
  or **Pencil** (hand-drawn on dotted paper; a chalkboard in the dark).
- **Theme**: Auto (follows your device), Light or Dark.
- **New quote** on the Habits tab fetches another quote from a free quotes service
  (`api.quotable.kurokeita.dev`). Nothing is asked until you press it; with no internet it picks from a
  short built-in list.
- **Activity map**: **Play** shows the map forming again, with sparks as each dot joins; the menu beside
  it sets how fast (Slow, Gentle, Normal, Fast).

## Prayer times (off until you turn them on)

**⋯ → Prayer times** at the bottom of the panel: tick the box, pick your city (or **Somewhere else** and
type the latitude and longitude) and the method used where you live.

- Ten minutes before each prayer the pill turns golden and counts down to it (**Asar · 09:59**), with
  a chime. At the time it says **Now**. If a pomodoro is running it is left alone: its countdown
  gets a golden oval of its own in the pill.
- Open the panel to start that prayer's timer (**Start**), tick it as done (**Already prayed**), or hide the
  reminder (✕). The first two need an activity with that prayer among its choices, like the built-in
  **Pray** (Subuh, Zohor, Asar, Maghrib, Isyak).
- The times are worked out on your computer from the place and the date. Nothing is sent anywhere.
  They can differ from your mosque's timetable by a few minutes.

## AI quota and the glow (off until you connect it)

If you run your own [9router](https://www.npmjs.com/package/9router), KaizeNotch can show how much of each AI
account's limit is left, and glow while an AI request is running. This works the same as on the Mac.

- **Connect:** tray icon → **Connect Your 9router…**, then type its address (`http://127.0.0.1:20128` when it runs on
  this computer) and its dashboard password. If a 9router is already running on this computer, the
  panel offers it once.
- **On the pill:** the limit closest to running out, for example **Claude 5h · 82%**: green from 50%,
  orange from 20%, red under that. During a session it is a small oval beside the activity.
- **The AI tab** has every limit with the time until it resets, the prepaid balance of accounts like
  DeepSeek, and 9router's own cost estimate (not a bill). There you also choose what the pill shows
  (nothing, the lowest of all, or one account).
- **The glow:** while a request runs through 9router, the pill glows in and out: lilac for Claude,
  teal for Codex, purple for the others. It gives way when a session is paused or its clock is
  running out. Switch it off with **Glow while AI works**. With Windows' animation effects off it
  is still, not breathing.
- **Private:** the address and your choices are in `ninerouter.json`; the password is in Windows
  Credential Manager. Nothing from 9router is in your shared report or the People list. A 9router on
  another computer must use `https://`, so the password never crosses the network readable.
- 9router does not publish these calls as an API, so an update of it can break this. The tab then says
  so, and the rest of KaizeNotch carries on.

## Start with Windows (off until you say yes)

KaizeNotch can open by itself when you sign in to Windows. It never switches this on without asking:

- The setup program (`...-setup.exe`) asks at the end of a first install: **Open KaizeNotch every
  time Windows starts?** Yes switches it on, No leaves it off. It does not ask again when you
  install an update, and a silent install never switches it on.
- If the setup did not ask (the `.msi`, Scoop or the portable zip), the app asks the first time you
  open the panel: **Open KaizeNotch when Windows starts?** Choose **Yes** or
  **Not now**. It asks once; your answer is kept in `autostart.json`. If you had already ticked
  **Start at Login** in the tray menu of an earlier version, it does not ask.
- **⋯ → Start with Windows** at the bottom of the panel shows whether it is on, and opens the switch
  at any time. The tray icon menu has the same switch.
- What it does: it adds one value, `KaizeNotch`, to your own `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run`,
  with the full path to the program in quotes. No administrator rights are needed and other users of the
  computer are not affected. Windows' own **Settings → Apps → Startup** and Task Manager's **Startup apps** list it and can
  switch it off too; the switch in KaizeNotch then shows off.
- If you move the program (a portable folder) or Scoop removes an old version, KaizeNotch fixes the entry the next
  time you start it by hand. It never creates the entry when the switch is off.
- Starting it by hand while it is already running does nothing but make the pill wave: only one copy runs.
- Uninstalling with the setup program's uninstaller removes the entry. With the `.msi`, switch
  **Start with Windows** off first; if an entry is left behind, remove the `KaizeNotch` value in
  Task Manager → Startup apps (or Settings → Apps → Startup).

## Your data

Everything stays on your computer, in plain files (unless you share your report or switch on [syncing](#your-sessions-on-all-your-devices)):

| | Folder |
|---|---|
| Windows | `%APPDATA%\KaizeNotch\` |
| macOS (for development) | `~/Library/Application Support/KaizeNotch/` |

`subjects.json` (activities), `categories.json` (your tabs), `study_sessions.csv` (one row per
session), `report.html` (the report, rebuilt after every session), `window.json` (where you dragged the pill)
`prayer.json` (your place and method for prayer times), `autostart.json` (whether you were asked about starting with Windows),
`ninerouter.json` (your 9router's address and what to show, if you connected one), `sync.json` (whether you sync, and what was synced)
and `speed.jsonl` (the speed log, below).

### Your sessions on all your devices

Off until you switch it on: log in, then **Account → Sync my sessions with my other devices**. Do the same
on each computer and phone that should take part.

- Finished sessions are synced: activity, category, choice and times. Not the list of activities, and not a
  timer that is still running. The time of a category you made yourself counts as Academic on a device that
  does not have it: add a category with the same name there.
- Logging out ends syncing on this device. Its sessions stay on it, and go to the account you next switch it on for.
- They are kept with your account, and only a log in of that account can read them.
- Nothing you have is changed or removed: each device only adds the sessions it does not have. The first
  time, a copy of your file is kept as `study_sessions.before-sync.csv`.
- A new session goes out at once; the others are looked for every five minutes while the app is open.
- Switching it off keeps your sessions here, and asks whether the copy online should be deleted. A device
  that still syncs puts its own sessions back there, so switch it off on those first.
- Deleting your account deletes the copy online too.

### Speed log

To see whether the app is getting slower or faster, it writes how long things took to `speed.jsonl`:
starting up, drawing the page, writing the report, and each call to the sign-in service and the
KaizeNotch service. One line holds the step's name, the milliseconds, the app version and whether
the service was reached, for example `{"t":1796885919,"v":"0.3.7","os":"windows","what":"PUT people/now","ms":212,"ok":true}`.
Every five minutes it also notes the memory and processor the app uses.
No username, activity or address is in it, and the file is never sent anywhere. It stays under
about half a megabyte (the older half is dropped). Set `KAIZENOTCH_SPEED=0` to switch it off.

`perf/speed.ipynb` is a notebook that reads it: a table of every step (usual time, slow end, against
a budget you can change), a chart per step over the days, a comparison of the newest version with the
one before, and a check of the public service from your computer. To run it:
`python -m pip install -r perf/requirements.txt`, then `jupyter lab perf/speed.ipynb`. To look at
another computer's numbers, copy its `speed.jsonl` into `perf/logs/`.

The only thing the app does on the internet without being asked is a check, at start and every six
hours, of where GitHub's "latest release" points. Nothing about you is sent.
(At start it also looks for a 9router on this same computer, until it has offered to connect one; that never leaves it.)

## Sharing (off until you turn it on)

**⋯ → Share** at the bottom of the panel (or the tray icon → **Share My Report on the Web…**) gives you a private link like
`https://…cloudfront.net/r/AbC123xyz789` that you can open on your phone or send to a friend.

- No account, no password. The app gets a random link and a secret; the secret is kept in
  Windows Credential Manager.
- The report is uploaded: habits, streaks, totals, and your newest 200 sessions with their start and
  end times. The **Sessions** switch in the share box leaves the session list out (totals only).
- It uploads when something changed; a tick shows on the open page within about 10 to 20 seconds, by itself.
- **Live:** the page also shows what you are doing right now ("Recite Quran · 12:40 left") within about
  5 seconds of starting. Turn that off with the **Live** switch in the share box if you only want totals.
- **Stop Sharing** deletes the copy from the server and the link stops working. Without internet the panel says
  **Still online** and KaizeNotch keeps trying, also after a restart, until the server confirms it.

## Build from source

You need [Rust](https://rustup.rs) and Node.js 20 or newer.

```
npm ci
npx tauri dev        # run it
npx tauri build      # Windows: makes the .msi and setup .exe
```

Tests and checks (run inside `src-tauri/`):

```
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo test -- --ignored live_share_round_trip   # talks to the real share service
```

Environment variables for testing: `KAIZENOTCH_DATA` (another data folder), `KAIZENOTCH_API`
(another share service; https or `http://127.0.0.1`).

## How it is built

| Part | Where | Job |
|---|---|---|
| Page | `ui/` (plain HTML, CSS, JS; no bundler) | The pill, the panel and the running timer |
| Store | `src-tauri/src/store.rs` | Reads and writes the data files |
| Report | `src-tauri/src/report.rs` | Builds the report data (same output as StudyNotch) |
| Share | `src-tauri/src/share.rs` | Register, upload and stop, with the secret in the credential store |
| App | `src-tauri/src/lib.rs` | Window placement, hover, tray menu, commands for the page |
| Start with Windows | `src-tauri/src/autostart.rs` | The Run-key entry (quoted path, per user), repair at start, the one-time question |
| Setup program | `src-tauri/windows/hooks.nsh` | The setup's own Start with Windows question, and cleaning up on uninstall |
| Account | `src-tauri/src/account.rs` | Log in, who sees me, change username, the People list, nudges |
| AI quota | `src-tauri/src/ninerouter.rs` | The owner's own 9router: connect, limits, the live stream behind the glow |
| Speed log | `src-tauri/src/speed.rs`, `perf/speed.ipynb` | Times each step into `speed.jsonl`; the notebook reads it |

Built with [Tauri 2](https://tauri.app): Rust underneath, the system web view for the interface.
The report template (`src-tauri/assets/report_template.html`) is a copy of
`scripts/study_report_template.html` in the StudyNotch repo; copy it again when that one changes.

## Releasing

1. Set the new version in `src-tauri/tauri.conf.json` (version and the window `url`), `src-tauri/Cargo.toml`, `package.json` and the two `?v=` in `ui/index.html`. `cargo test` fails if they disagree.
2. Merge that into `main` through a pull request (`main` does not take direct pushes).
3. On `main`: `git tag v0.2.0 && git push origin v0.2.0`. The Release workflow builds and publishes the files. A pushed tag cannot be moved, so if the code is wrong, use the next version number. To try the build first without publishing: Actions > Release > Run workflow.
4. Update `bucket/kaizenotch.json` in the scoop-bucket repo (version, url, hash from `SHA256SUMS.txt`).

## License

MIT

## People (optional account)

**⋯ → People** at the bottom of the panel opens a log in form. An account is optional: everything else
works the same without one.

- **Sign up** with a username (3 to 20 letters, digits or `_`), an email and a password. A code is
  sent to the email to confirm it. A forgotten password is reset the same way.
- **Logged in**, a **People** tab appears beside your categories. It lists the people who chose to be
  shown: who is focusing now, on which category, and the time left.
- **Who sees me** is yours to choose, and starts as Private:
  - **Private:** nobody sees you. You still see the people who are shown to you.
  - **Selected:** only the people whose usernames you add (up to 50) see you. Nobody else does, and
    you are not on the web page.
  - **Anyone:** everyone sees you, also on the public web page.

  What they see is your username, whether you are focusing, the category and the time left.
  The activity's name is not shown unless you tick **Also show the activity's name** under Who sees
  me: then the list says, for example, "Personal · Eat" (the name only, never the choice you picked
  inside it; at most 40 characters). It is off until you tick it, and it is remembered on this
  computer. Switching to Private removes you from the list; your selected names are kept for next time.
- **Nudge**: click someone in the list and pick one of four short messages ("Study, study!", "Focus
  with me?", "You can do it!", "Take a break"). It shows on their pill for a few seconds with your
  username, with the system's notification sound. You must be shown (Selected or Anyone), and you
  can only nudge someone who is shown to you.
  Under the messages you pick the **Sound** it arrives with: Default (the system's notification
  sound), Ding, Chimes, Notify, Tada or Chord. Clicking one plays it, and it is remembered for your
  next nudges. They are sounds that come with Windows; only the number of the sound is sent. Someone
  on an older version hears the default sound.
- **Your own message and voice**: tick **Let people send me their own messages and voices** under
  Who sees me if you want to get them. It is off until you tick it. For people who ticked it, a box
  to type your own message (60 characters) and **Upload voice…** appear under their name. Pick any
  sound file (MP3, WAV, M4A); the first 5 seconds are used, and it plays on their computer when the
  nudge arrives. Only the one you nudge sees the message or hears the voice. The app turns the file
  into a plain short WAV on your computer before sending it. **Delete voice** removes your voice from the
  service; logging out keeps it there, deleting your account removes it.
- **Account** on the People tab has **Log out** (it takes you off the list and makes this computer
  forget the account) and **Delete…** (removes the account for good).
- **Change your username** in the same place: type the new one and press **Change**. It is what
  other people see from then on. You still log in with your email or your first username (the
  sign-in service cannot rename an account, so the first name stays yours and nobody else can take
  it). A name that an account or another person uses is refused. You can change it once a minute,
  and a name you give up is kept for you for 30 days. People who had added your old name to their
  Selected list need to add the new one.

The password is never stored. The log in is kept in Windows Credential Manager; `account.json` in the
data folder holds only the username.
