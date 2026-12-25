# How fractalWM works and looks

## Words

- **Layout**: the tree of docked windows.
- **Split**: a row or a column in the layout. Its children can be windows or other splits.
- **Desktop**: the one leaf that is always there. Windows that are not docked float on it.
- **Tabs**: windows that share one place in the layout. One of them is in front.
- **Camera**: which part of the layout fills the screen now.
- **View**: a window or a space in the layout with a name, to go back to.
- **Backdrop**: the window that fractalWM puts between the windows in use and the rest.
- **Picture**: a live, shrunken view of a window, drawn on the backdrop.

## Parts

| File | What it does |
|---|---|
| `layout.rs` | The tree: dock, undock, move a gap |
| `camera.rs` | Moves between levels, and remembers where you were |
| `scene.rs` | Turns the layout and the camera into places on the screen, and a pointer position into a drop |
| `paint.rs` | Draws outlines and icon tiles |
| `saved.rs` | Turns layouts into text and back, and tells which open window is which saved one |
| `screen.rs` | One monitor: keeps the real windows on it in step with its layout |
| `manager.rs` | Ties the monitors and the virtual desktops together, and saves the layouts |
| `stage.rs` | The backdrop, the pictures and the outlines |
| `rescue.rs` | Puts every window back, also after a kill |
| `keys.rs`, `tray.rs`, `ask.rs` | The shortcuts, the icon by the clock with its menu, and the window that asks for a name |
| `startup.rs` | Starting when the user signs in |
| `win.rs`, `events.rs`, `main.rs` | Calls to Windows, the event queue, and the main loop |

The first five know nothing about Windows and have ordinary tests. The rest is tested by `tests/app.rs`. It can't plug in a monitor or make a virtual desktop, so a debug build can be told to pretend, with `mod pretend` in `win.rs`, and to use another registry key than the real one for starting at sign-in. A release has neither, so the tests that need them only run in a debug build.

## Rules that keep windows safe

- **No window is ever hidden.** A window that is out of view sits below the backdrop. If fractalWM dies, the backdrop goes with it and every window is still there. The Desktop on its own has no backdrop, so docked windows are moved past the edge of the screen then. The second copy brings them back, and if that is gone too, the next start does.
- **fractalWM tracks which windows it has moved.** A window it has not moved is the user's, so its place is read again just before the first move. A floating window that is back home is the user's again.
- **The places of the windows are saved before anything moves**, in `%LOCALAPPDATA%\fractalWM\windows.txt`. A second copy of the program waits for the first to end. If the file is still there by then, it puts the windows back.
- **Only windows that fractalWM moved are put back.** The user may have moved the others since. A window that its app hides, or that goes to another virtual desktop, is put back at once.
- **fractalWM does not run as administrator.** Its saved file and the program itself are in folders that any program of the user can change, and an administrator must not trust those. It could be offered again once an installer puts fractalWM in a protected folder.
- **Windows' own snapping is off while fractalWM runs.** The change is not written to the user's settings, so signing out undoes it too. The saved file holds how it was, and the second copy sets that again after a kill. Windows also needs this setting to let the user drag a maximised window by its title bar. So it is on while the window in use is maximised, and only snapping at the edges stays off then.
- **A saved layout only takes a window that is certainly the same one.** That is the same window of the same running program, or one whose program, class and title all match, while no other window that floats there and no other empty place does. A mark for unsaved changes and a count of messages in the title are left out. It has to happen within 30 seconds after the window opened, and never after the user moved it.
- **A save that fails is tried again.** An antivirus scan can hold a file for a moment, and Windows doesn't let it change then. At the end, fractalWM waits up to three seconds for that, after the windows are back.
- **A saved file is not trusted.** Other programs of the user can write to it. A layout that makes no sense is left out, and there are limits to the size of the file, the depth and the number of windows. Windows that are missing are hidden in the layout, so they take no space.
- **A saved layout that can't be used is kept**, as `layouts.old`, because the next save would write over it.
- **A window that was maximised is maximised again** when it floats at home, with the normal size it had. Moving it on the Desktop gives it a new size, as it does without fractalWM. If its app hides it, only its normal size comes back, because Windows shows a window that it maximises.
- **Windows does not get to raise the backdrop.** It would do that when the user clicks it, and hide the windows in use or the rows of tabs.
- **A window on a virtual desktop that is not in view stays where it is.** fractalWM only moves it when the user is there, or to put it back at the end.
- **Windows on an unplugged monitor are let go.** Its layouts are saved under Windows' name for that monitor, and wait until it is back. Only a window that never closed goes back to its place there at any time. For another one, the rules for a saved layout hold.
- **Only the user turns on starting at sign-in.** It is one value, `fractalWM`, in the user's own `Run` key, with the path of the program that wrote it. The tick in the menu is read from there, and from the mark that Task Manager leaves when the user switches it off there. After the program moves, the tick is gone until the user turns it on again.
- **Signing out does not change the layout.** Apps close one by one then, so fractalWM puts the windows back and stops listening first.
- **An app may refuse a size.** fractalWM asks twice, then learns the smallest size the app takes.

## When a window becomes a picture

A window is real when its space is at least 400 by 240, before display scaling, and at least as large as the app says it needs. Three columns fit on a laptop screen that way. Below that it is a live picture. Below 110 by 76 it is a tile in the app's own colour with its icon. A window on its own is always real.

## Monitors and virtual desktops

Each monitor has a backdrop, a camera and a layout of its own for every virtual desktop. A window that is dragged to another monitor is handed over as soon as the pointer gets there, together with its place from before the drag. Pressing Esc brings it back.

Windows does not say which virtual desktop is in view, only which one a window is on. So fractalWM asks a window that is in view. On a desktop without windows nobody can tell, and fractalWM shows nothing there until one opens. All such desktops share one layout, for windows that show on every desktop.

A window that shows on every desktop has a place in the layout of each. The places on the desktops that are not in view wait for it, as those in a saved layout do.

## Where a drop lands

Within 24 px of the edge of the screen, a window docks along that edge. The outer 28% of a docked window docks beside it. From 34% inwards it becomes a tab. In between it goes back, so that a small slip does not turn one into the other.

## Tabs

The tabs in the back lie below the backdrop, already at their size, so switching is instant. The row of tabs shows in a place of at least 240 by 160. In a smaller one, only the window in front shows, as a picture or an icon.

## Look

fractalWM should feel like part of Windows, so it brings no colours or typeface of its own.

| Token | Value |
|---|---|
| Background | The user's own wallpaper |
| Accent, for the drop slot and the outline of the picture under the pointer | The user's Windows accent colour |
| Drop slot | Accent at 25%, with a 2 px outline |
| Picture outline | Accent, 3 px |
| Row of tabs | 30 px high, 4 px above the window, tabs up to 220 px wide |
| Row of tabs, light and dark | `#e8e8e8` and `#202020`, the tab in front `#ffffff` and `#3a3a3a` |
| Gap between windows | 8 px |
| Corners | 8 px, the same as Windows 11 |
| Motion | 240 ms, slowing down at the end |
| Text | Windows' own menus, notices and message boxes. Tabs use the font of the menus |

Pixels here are before display scaling.

## What shows

| Always | One step away |
|---|---|
| The windows | Shortcuts, in the menu |
| Pictures of windows that don't fit | Float all windows, in the menu |
| | Saved views, in the menu |
| | Start when I sign in, in the menu |
| The icon by the clock | |
| A row of tabs, only where windows share a place | |
| The drop slot, only while dragging | |