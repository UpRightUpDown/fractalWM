# How FractalWM works and looks

## Words

- **Layout**: the tree of docked windows.
- **Split**: a row or a column in the layout. Its children can be windows or other splits.
- **Desktop**: the one leaf that is always there. Windows that are not docked float on it.
- **Camera**: which part of the layout fills the screen now.
- **Backdrop**: the window that FractalWM puts between the windows in use and the rest.
- **Picture**: a live, shrunken view of a window, drawn on the backdrop.

## Parts

| File | What it does |
|---|---|
| `layout.rs` | The tree: dock, undock, move a gap |
| `camera.rs` | Moves between levels, and remembers where you were |
| `scene.rs` | Turns the layout and the camera into places on the screen, and a pointer position into a drop |
| `paint.rs` | Draws outlines and icon tiles |
| `manager.rs` | Keeps the real windows in step with the layout |
| `stage.rs` | The backdrop, the pictures and the outlines |
| `rescue.rs` | Puts every window back, also after a kill |
| `win.rs`, `events.rs`, `tray.rs`, `main.rs` | Calls to Windows, the event queue, the icon by the clock, and the main loop |

The first four know nothing about Windows and have ordinary tests. The rest is tested by `tests/app.rs`.

## Rules that keep windows safe

- **No window is ever hidden.** A window that is out of view sits below the backdrop. If FractalWM dies, the backdrop goes with it and every window is still there.
- **FractalWM tracks which windows it has moved.** A window it has not moved is the user's, so its place is read again just before the first move. A floating window that is back home is the user's again.
- **The places of the windows are saved before anything moves**, in `%LOCALAPPDATA%\FractalWM\windows.txt`. A second copy of the program waits for the first to end. If the file is still there by then, it puts the windows back.
- **Only windows that FractalWM moved are put back.** The user may have moved the others since. A window that its app hides, or that goes to another virtual desktop, is put back at once.
- **FractalWM does not run as administrator.** Its saved file and the program itself are in folders that any program of the user can change, and an administrator must not trust those. It could be offered again once an installer puts FractalWM in a protected folder.
- **Windows' own snapping is off while FractalWM runs.** The change is not written to the user's settings, so signing out undoes it too. The saved file holds whether it was on, and the second copy turns it back on after a kill.
- **An app may refuse a size.** FractalWM asks twice, then learns the smallest size the app takes.

## When a window becomes a picture

A window is real when its space is at least 400 by 240, before display scaling, and at least as large as the app says it needs. Three columns fit on a laptop screen that way. Below that it is a live picture. Below 110 by 76 it is a tile in the app's own colour with its icon. A window on its own is always real.

## Look

FractalWM should feel like part of Windows, so it brings no colours or typeface of its own.

| Token | Value |
|---|---|
| Background | The user's own wallpaper |
| Accent, for the drop slot and the outline of the picture under the pointer | The user's Windows accent colour |
| Drop slot | Accent at 25%, with a 2 px outline |
| Picture outline | Accent, 3 px |
| Gap between windows | 8 px |
| Corners | 8 px, the same as Windows 11 |
| Motion | 240 ms, slowing down at the end |
| Text | Windows' own menus, notices and message boxes |

Pixels here are before display scaling.

## What shows

| Always | One step away |
|---|---|
| The windows | Shortcuts, in the menu |
| Pictures of windows that don't fit | Float all windows, in the menu |
| The icon by the clock | |
| The drop slot, only while dragging | |