# Napoleon: Total War mods

Fixes for the Steam version of Napoleon: Total War (Definitive Edition), in one small DLL: borderless
fullscreen that does not pause the game, and (in testing) a fix for joins that end in "No response from
host". This repository was called `napoleon-borderless` before; old links still work.


- **Fullscreen becomes borderless fullscreen.** Alt-tab is instant, a second monitor works normally,
  and the game no longer minimises itself when you click away.
- **Alt-tab no longer pauses the game.** In the game's own Fullscreen, alt-tab minimises the game and
  it stops completely, which in multiplayer stops the battle for everyone. With this it keeps running.
- **Keeps running when minimised** (in Windowed mode too). Use the game's own pause in single player.
- **Windowed at your monitor's resolution** also loses its frame (the same result as Fullscreen).
- **The mouse stays inside the game** while it is in front, so edge scrolling works with two monitors.
  It is let go as soon as you alt-tab.

- **Joining a friend when the two routers will not connect** (in testing, off by default): a third way to
  connect, through Steam's own servers. See [Multiplayer connection settings](#multiplayer-connection-settings).

No game data is touched, so you can still play
multiplayer with friends who do not have it.

## Install (easy way)

1. Close the game.
2. Download **`Napoleon-Borderless.bat`** from the [latest release](../../releases/latest).
3. Double-click it and choose **1**. It finds the game through Steam, downloads the latest version
   from this page's releases, checks the download (SHA-256) and copies it into the game folder.
   Windows may warn about a downloaded script: it is plain text, so you can open it in Notepad and
   read it first.
4. Start Napoleon from Steam as usual. In **Options > Graphics** use **Fullscreen**
   (or Windowed at your monitor's resolution).

Run the .bat again to update (**1**), uninstall (**2**) or open the game folder (**3**).

Updating from v0.1.x (the Steam launch option version): just choose **1**. It removes the old launch
option for you (Steam has to restart for that, it asks first).

## Test builds

A test build is a pre-release (a release marked "pre-release" on GitHub, for example `v0.4.0-test`)
with fixes that are still being tried, for example for joining a friend's multiplayer game. The normal
`Napoleon-Borderless.bat` ignores pre-releases, so it never installs one by accident.

To try one, download **`Napoleon-Borderless-TEST.bat`** from the pre-release and double-click it:

- **1** installs the newest pre-release (checked with SHA-256 like the normal one). Before it changes
  anything it copies what you have now (`dinput8.dll`, `napoleon-fixes.ini`, `napoleon-fixes.version`,
  whichever exist) into `napoleon-fixes-before-test\` in the game folder. The test's own
  `napoleon-fixes.ini` is installed, because it has the test settings switched on; your old one is in
  the backup. Installing another test build later keeps the first backup, so it is always what you had
  before testing.
- **2** goes back to what you had: it puts the backed-up files back, removes the test files you did not
  have before, and deletes the backup folder. The log is kept as `napoleon-fixes-test.log`, so you can
  still send it. It tells you which state you are in (for example "back to v0.2.1").
- **3** opens the game folder and **4** opens the log in Notepad.

**Network fixes only:** `Napoleon-Network-TEST.bat` is the same test install with every window fix
switched off in the installed `napoleon-fixes.ini` (`fullscreen_as_borderless`, `keep_running_minimised`,
`borderless_windowed`, `stretch_to_monitor`, `confine_cursor` all `false`). The game's window works exactly
as it does without the patch; only the network fixes and the log are on. Use it if the borderless window
causes you trouble, for example with a custom Fullscreen resolution. Its options are the same as above,
and either test .bat's **2** goes back to what you had.

If you run the normal `Napoleon-Borderless.bat` while a `napoleon-fixes-before-test\` folder exists, it
warns you about it once and leaves it alone.

## Install by hand

1. Download `napoleon-fixes-<version>.zip` from the [latest release](../../releases/latest) and unzip it.
2. Close the game. Open the game folder from Steam: in your **Library** list on the left,
   **right-click Napoleon > Manage > Browse local files**.

   ![Steam library: right-click Total War: NAPOLEON, then Manage, then Browse local files](images/steam-browse-local-files.png)

   Or: right-click Napoleon > **Properties... > Installed Files > Browse...**

   ![Steam Properties: Installed Files, then Browse](images/steam-properties-installed-files.png)

3. Copy `dinput8.dll` and `napoleon-fixes.ini` into that folder (next to `Napoleon.exe`).
4. Start the game as usual.

Uninstall: delete `dinput8.dll`, `napoleon-fixes.ini`, `napoleon-fixes.log` and the `napoleon-fixes-logs` folder.

## Settings

Open `napoleon-fixes.ini` (in the game folder) in Notepad. Every fix can be turned off with
`true` / `false`; changes apply the next time the game starts. The installer keeps your settings when
it updates.

| Setting | Default | What it does |
|---|---|---|
| `fullscreen_as_borderless` | true | The game's Fullscreen becomes borderless fullscreen |
| `keep_running_minimised` | true | The game keeps running while minimised |
| `borderless_windowed` | true | Windowed at the monitor's resolution loses its frame |
| `stretch_to_monitor` | true | Borderless fullscreen at a lower resolution fills the monitor |
| `confine_cursor` | true | The mouse stays inside the game while it is in front |
| `log` | true | Writes `napoleon-fixes.log` next to the game |

### Multiplayer connection settings

The game connects two players in two ways at once: Steam peer-to-peer and a direct IP connection. With some
routers neither gets through, and the join ends in "No response from host". On top of that, the game gives up
on both ways as soon as one of them fails.

`steam_route` adds a third way over Steam's newer networking, which goes through Steam's own servers when it
has to, so neither router has to let the other player in. **Both players need it**: with anyone who does not
have it, the game connects as it always did. It is off by default while it is being tested; the test builds
switch it on. The defaults of this section are the game's own behaviour, except that the log is on.

| Setting | Default | What it does |
|---|---|---|
| `net_log` | true | Logs what a join is doing: the game's connection state, each connection attempt and how it ended (for example "timeout during connect"), whether Steam connected directly or through its relay, and Steam's peer-to-peer error. Steam IDs show only their last 4 digits and IP addresses only `a.b.x.x`, so the log can be posted in an issue. Needs `log = true` |
| `net_poll_ms` | 50 | How often (milliseconds) `net_log` asks Steam about a join that is still connecting (10 to 1000). Settled connections are asked at most every 250 ms |
| `relay_join` | false | When you join: lets Steam route the connection through its own servers if the two PCs cannot connect directly (the game turns this off). Only the route changes, not the game data. A relayed game may have a little more lag. It also turns relay on for the host's own connection to itself when you host (the game uses the same code). It helps when only the direct way is blocked (tested), but in a real failed join it was not enough |
| `relay_host` | false | The same for games you host (the connection other players join) |
| `join_window_seconds` | 15 | How long a join may take before "No response from host" (5 to 300; the game's own value is 15) |
| `socket_timeout_seconds` | 10 | How long each connection attempt may take inside that time (1 to 120; the game's own value is 10) |

| `join_fix` | false | When one of the game's two ways to connect fails, the other one goes on (the game drops both) |
| `steam_route` | false | The third way described above, when you join and when you host. Turns `join_fix` on as well. Set `join_window_seconds` to 40 with it |
| `steam_route_delay_seconds` | 5 | How long the game's own two ways get before the Steam route is tried as well (0 to 60) |
| `steam_route_test` | false | Testing only: joins use nothing but the Steam route, and only through Steam's servers |

If something goes wrong, `napoleon-fixes.log` says what was fixed and what failed. Attach it to an issue. The
logs of the last 10 starts before that are in `napoleon-fixes-logs\`.

## Measured

Frames the game ran per 2 seconds on the main menu (one PC, 2026-12-13):

| | in front | minimised | behind other windows |
|---|---|---|---|
| Game's own Fullscreen | ~3000 | 0 | 0 |
| Game's own Windowed | ~2200 | 0 | ~2200 |
| With this fix | ~2100 | ~2000 | ~2000 |

0 means the game has stopped. In multiplayer, that is the pause everyone else sees.

## Notes

- Needs Windows 10 or 11 and the current Steam version of the game. If a game update changes the
  parts it relies on, it switches those fixes off by itself (the log says which) instead of breaking.
- Another mod that also uses a `dinput8.dll` cannot be installed at the same time. The installer asks
  before replacing one, keeps it as `dinput8.dll.other-mod-backup`, and puts it back on uninstall.
- It cannot fix a friend who does not have it: if they alt-tab out of the game's own Fullscreen,
  the game still pauses for everyone. Give them this, or have them play Windowed and not minimise.

## How it works

`dinput8.dll` is loaded by the game at start (the game uses DirectInput, and Windows looks in the
game folder first). It forwards everything to the real `dinput8.dll` in System32, and on the side:

- creates the game's Direct3D 9 device as a windowed device when the game asks for exclusive
  fullscreen, and makes the fullscreen window a borderless popup over the monitor;
- stops the game's focus-loss handler from minimising the window and resetting the display mode;
- hides "minimised" from the game's frame loop, so it keeps updating.
- with `net_log` on, reads the state of the game's Steam join sockets from the game's Steam
  callback thread (asking Steam at most every `net_poll_ms` while a join is connecting) and logs
  changes (it does not change them); the other `[network]` settings change the arguments the game
  passes when it opens those sockets;
- with `steam_route` on, opens an ISteamNetworkingSockets connection next to the game's sockets and shows it to
  the game as one of its own, by answering the game's calls for that socket.

Each change hooks one call made from one known place in `Napoleon.exe`. Those places are checked
against the exe's bytes at start, and any that do not match are left alone.

## Building

- `dll/`: the fix itself (Rust). Needs the `i686-pc-windows-msvc` target
  (`rustup target add i686-pc-windows-msvc`) and Visual Studio's C++ build tools.
  `powershell -ExecutionPolicy Bypass -File dll\build.ps1` runs the tests and makes
  `dll/dist/napoleon-fixes-<version>.zip` and its `.sha256`. With `-Test` the settings file in the zip has the
  network fixes switched on (for a pre-release).
- `build.ps1`: builds `dist/Napoleon-Borderless.bat` and `dist/Napoleon-Borderless-TEST.bat` from `src/`
  (the same installer; the TEST one only has a flag set).
- Tests: `tests/test-modules.ps1` (Steam config logic, on copies), `tests/test-testbat.ps1` (the test-build
  install and remove, on a fake game folder with GitHub stubbed) and `tests/test-bat.ps1` (the built .bat files).

A release has three files: `Napoleon-Borderless.bat`, `napoleon-fixes-<version>.zip` and
`napoleon-fixes-<version>.zip.sha256`.
