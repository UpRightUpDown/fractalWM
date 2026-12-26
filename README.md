# fractalWM

A window manager for Windows. You dock windows beside each other, dock more windows inside the space of one of those, as deep as you like, and zoom between the levels. When you zoom out, a window that no longer fits turns into a live picture of itself, so you can still see what it is doing. Click the picture to zoom back in.

The idea comes from [TrellisWM](https://trelliswm.app), which is a Mac app. fractalWM is written from scratch and shares no code with it.

## Install it

You need Windows 11.

1. Download `fractalWM-1.2.0-setup.exe` from the [latest release](https://github.com/UpRightUpDown/fractalWM/releases/latest).
2. Open it. It asks nothing: it installs fractalWM for you only, and starts it.
3. Windows may say that it protected your PC, because the file is not signed: that needs a certificate that costs money every year. Click **More info**, then **Run anyway**.

When there is a new version, fractalWM tells you once, and its menu starts with **Update to** that version. A click on the notice opens the menu too. Choose that item, and fractalWM downloads the new version and installs it. Your windows go back to where they were for a moment, and then the layout returns. You can also open the setup file of a new version yourself.

To remove fractalWM, use Installed apps in Windows' settings. That also deletes your saved layouts and views.

## Run it

The installer starts it. Later on, open fractalWM from the Start menu. The first time, no window moves, and a notice says how to begin. After that, the layout you had comes back. An icon appears by the clock. Right-click it for the menu, which also has a list of the shortcuts.

## Use it

| To do this | Do this |
|---|---|
| Dock a window | Drag it to an edge of the screen, or to an edge of another window |
| Nest a window | Drag it to an edge of a docked window that runs the other way |
| Let windows share a place, as tabs | Drag a window to the middle of a docked one |
| Show another tab | Click it, or Ctrl+Alt+Page Down or Page Up |
| Give the tabs another order | Drag a tab along its row |
| Close a window from its tab | The cross on the tab, or a click with the middle button |
| Take a window out of the tabs | Drag its tab out of the row, or drag the window |
| Float a window again | Drag it onto the Desktop, the space where windows float |
| Move a window that is a picture | Drag the picture. It docks the same way |
| Call off a drag, of a window, a picture, a tab or a gap | Press Esc |
| See everything, or go back | Ctrl+Alt+Space, or click the icon by the clock |
| Go to a window | Click its picture |
| See the name of a picture or a tab | Keep the pointer on it |
| Step out or in one level | Ctrl+Alt+Up or Down, or Alt and scroll |
| Go sideways | Ctrl+Alt+Left or Right. Add Shift to Up or Down to go up or down |
| Go back or forward | Ctrl+Alt+[ or ] |
| Give one window the whole screen, or go back | Maximise and restore it as always, or Ctrl+Alt+Enter |
| Give what you see a name, to come back to it | Saved views, then Save this view, in the menu of the icon by the clock |
| Go to a saved view | Ctrl+Alt+1 to 9 for the first nine, or the menu |
| Resize two neighbours | Drag the gap between them |
| Dock windows that run as administrator | Dock administrator windows, in the menu. It is off at first, see below |
| Update fractalWM | Update to the new version, at the top of the menu when there is one |
| Start fractalWM when you sign in, or stop that | Start when I sign in, in the menu. It is off at first |

Every monitor has its own layout, and so does every virtual desktop. A window that you show on all virtual desktops can have a place on each. Drag a window to another monitor to dock it there. Shortcuts are for the monitor with the window in use. When you unplug a monitor, its windows float on the ones that are left, and they go back to their places when you plug it in again.

Quit from the menu, and every window goes back to where it was. The same happens if fractalWM is killed, because a second copy of it waits for that.

The layout comes back when you start fractalWM again, also after a restart of the PC. A window that is still open, or opens again, gets its place back. For 10 minutes after the start, a window with another title than before can have a place of its own program too. The one with the most similar title goes first, and windows that look the same fill the places in order. After that, fractalWM has to be sure which one it was: the same program with the same title, and no other floating window or empty place like it. Any other window floats. A window gets its place in the first 30 seconds after it opened, so one that you are already using is never pulled away. A place that nobody comes back to is forgotten after 30 days.

A saved view follows its window or space when that moves in the layout, and is gone when its last window closes or floats. Views come back with the layout.

On many keyboards, Ctrl and Alt together are the same as Alt Gr, which types characters such as { and @. fractalWM leaves those alone, and a notice at the start says which shortcuts that costs you. The menu and its list of shortcuts only show the ones that work.

fractalWM keeps the layout in `%LOCALAPPDATA%\fractalWM\layouts.txt`, with the title and the program of each window in it. The file stays on your PC.

About once a day, fractalWM asks GitHub for the number of the newest version. That is the only thing it goes online for, apart from downloading an update that you asked for. It sends nothing about you or your windows.

Windows has its own snapping, at the edges of the screen and with the Windows key and an arrow. fractalWM turns that off while it runs, because both would grab the same window, and turns it back on when it ends. While the window you use is maximised, the Windows key and an arrow still work on it.

## Windows that run as administrator

Windows does not let a normal app move windows that run as administrator, such as Task Manager, so they stay floating at first. To dock them like any other window, choose **Dock administrator windows** in the menu. Windows asks for permission once. This only works when your own Windows account is an administrator.

fractalWM then puts a small helper in `C:\Program Files\fractalWM`, which runs as administrator while fractalWM runs. The helper can move, resize, maximise, restore and restack windows. It can't type, click, read what is in a window, open files or start programs. Any other program on your PC can ask it for the same things, so in the worst case one could move your administrator windows around. Choose the menu item again to take the helper away. fractalWM itself refuses to run as administrator, because other programs could then use it to get those rights.

Two things work differently for an administrator window. Its tab has no cross, because the helper can't close windows, so close it with its own button. And while you use it, Alt and scroll does not work, because Windows does not tell other programs about the wheel then. The shortcuts do.

## Work on it

[docs/design.md](docs/design.md) explains how it works and what it looks like. You need [Rust](https://rustup.rs) and the Windows SDK. To build and start it:

```
cargo build --release
target\release\fractalwm.exe
```

Before you push:

```
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

`tests/app.rs` runs the real program with windows of its own on a separate desktop that you can't see, so it does not touch your windows. Quit fractalWM first, because only one copy can run.