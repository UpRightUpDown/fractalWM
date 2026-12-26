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
- **Administrator window**: a window of a program that runs as administrator. Windows does not let fractalWM move it.
- **Helper**: a small program that runs as administrator, and moves administrator windows for fractalWM.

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
| `keys.rs`, `tray.rs` | The shortcuts, and the icon by the clock with its menu |
| `dialog.rs`, `ask.rs`, `shortcuts.rs` | What fractalWM's own windows share, the one that asks for a name, and the one that lists the shortcuts |
| `startup.rs` | Starting when the user signs in |
| `acts.rs` | The few things that fractalWM does to a window of another program, and how it asks the helper for one |
| `helper.rs`, `bin/fractalwm-helper.rs` | What fractalWM and the helper both know, and the helper itself |
| `reach.rs` | Asks the helper when Windows refuses, starts it, and puts it in place or takes it away |
| `release.rs`, `update.rs` | What versions are called on GitHub, and finding and installing a new one |
| `win.rs`, `events.rs`, `main.rs` | Calls to Windows, the event queue, and the main loop |

The first five and `release.rs` know nothing about Windows and have ordinary tests, and so does the way `acts.rs` writes a request down. The rest is tested by `tests/app.rs`. It can't plug in a monitor or make a virtual desktop, so a debug build can be told to pretend, with `mod pretend` in `win.rs`, and to use another registry key than the real one for starting at sign-in. A release has neither, so the tests that need them only run in a debug build.

## Rules that keep windows safe

- **No window is ever hidden.** A window that is out of view sits below the backdrop. If fractalWM dies, the backdrop goes with it and every window is still there. The Desktop on its own has no backdrop, so docked windows are moved past the edge of the screen then. The second copy brings them back, and if that is gone too, the next start does.
- **fractalWM tracks which windows it has moved.** A window it has not moved is the user's, so its place is read again just before the first move. A floating window that is back home is the user's again.
- **The places of the windows are saved before anything moves**, in `%LOCALAPPDATA%\fractalWM\windows.txt`. A second copy of the program waits for the first to end. If the file is still there by then, it puts the windows back.
- **Only windows that fractalWM moved are put back.** The user may have moved the others since. A window that its app hides, or that goes to another virtual desktop, is put back at once.
- **fractalWM does not run as administrator.** Its saved file and the program itself are in folders that any program of the user can change, and an administrator must not trust those. The helper does, and it is small for that reason.
- **Windows' own snapping is off while fractalWM runs.** The change is not written to the user's settings, so signing out undoes it too. The saved file holds how it was, and the second copy sets that again after a kill. Windows also needs this setting to let the user drag a maximised window by its title bar. So it is on while the window in use is maximised, and only snapping at the edges stays off then.
- **A saved layout only takes a window that is certainly the same one**, once it has been back for 10 minutes. That is the same window of the same running program, or one whose program, class and title all match, while no other window that floats there and no other empty place does. A mark for unsaved changes and a count of messages in the title are left out. It has to happen within 30 seconds after the window opened, and never after the user moved it.
- **In those 10 minutes, a window that looks like the saved one is enough.** Apps open again with other titles, and several windows of one app can look the same. fractalWM waits until no such window has opened for 3 seconds. Then the places go to windows with the same program file name and class: the ones with the most words of the title in common first, and the rest in order. A Store app has to share a word, because Windows shows them all with one program. When a window that got its place this way closes in that time, the place waits for the next one, because it may only have asked the user to sign in.
- **A save that fails is tried again.** An antivirus scan can hold a file for a moment, and Windows doesn't let it change then. At the end, fractalWM waits up to three seconds for that, after the windows are back.
- **A saved file is not trusted.** Other programs of the user can write to it. A layout that makes no sense is left out, and there are limits to the size of the file, the depth and the number of windows. Windows that are missing are hidden in the layout, so they take no space.
- **A saved layout that can't be used is kept**, as `layouts.old`, because the next save would write over it.
- **A window that was maximised is maximised again** when it floats at home, with the normal size it had. Moving it on the Desktop gives it a new size, as it does without fractalWM. If its app hides it, only its normal size comes back, because Windows shows a window that it maximises.
- **The backdrop goes to the bottom when Windows refuses it a place below an administrator window.** It would stay above everything otherwise, and hide every window. The windows that should be out of view go below it.
- **Windows does not get to raise the backdrop.** It would do that when the user clicks it, and hide the windows in use or the rows of tabs.
- **A window on a virtual desktop that is not in view stays where it is.** fractalWM only moves it when the user is there, or to put it back at the end.
- **Windows on an unplugged monitor are let go.** Its layouts are saved under Windows' name for that monitor, and wait until it is back. Only a window that never closed goes back to its place there at any time. For another one, the rules for a saved layout hold.
- **Only the user turns on starting at sign-in.** It is one value, `fractalWM`, in the user's own `Run` key, with the path of the program that wrote it. The tick in the menu is read from there, and from the mark that Task Manager leaves when the user switches it off there. After the program moves, the tick is gone until the user turns it on again.
- **Signing out does not change the layout.** Apps close one by one then, so fractalWM puts the windows back and stops listening first.
- **An app may refuse a size.** fractalWM asks twice, then learns the smallest size the app takes. A window that is larger than its place stays on its own monitor.

## When a window becomes a picture

A window is real when its space is at least 400 by 240, before display scaling, and at least as large as the app says it needs. Three columns fit on a laptop screen that way. Below that it is a live picture. Below 110 by 76 it is a tile in the app's own colour with its icon, and with its name where that fits. A window on its own is always real.

## A window on its own

It is maximised the way Windows does it: no border, no gap, and the button that restores it. That holds for the user's own maximise button and for fractalWM's shortcuts. fractalWM remembers the size that the window had when it floats, and gives that back when it floats again or when fractalWM ends. Restoring the window goes back to the view the user came from. Pulling it down by its title bar takes it out of the layout. Like any docked window that is dragged out, it keeps the size of its place then.

A window that can't be maximised fills the screen inside the gap instead. Tabs keep their row above them, until the user maximises one. That covers the row, and restoring it brings the row back.

While the window grows, everything behind it stays as it was. While it has the screen, pictures of the view to go back to wait behind it. So nothing flashes in either direction.

## Monitors and virtual desktops

Each monitor has a backdrop, a camera and a layout of its own for every virtual desktop. A window that is dragged to another monitor is handed over as soon as the pointer gets there, together with its place from before the drag. Pressing Esc brings it back.

Windows does not say which virtual desktop is in view, only which one a window is on. So fractalWM asks a window that is in view. On a desktop without windows nobody can tell, and fractalWM shows nothing there until one opens. All such desktops share one layout, for windows that show on every desktop.

A window that shows on every desktop has a place in the layout of each. The places on the desktops that are not in view wait for it, as those in a saved layout do.

## Where a drop lands

Within 24 px of the edge of the screen, a window docks along that edge. The outer 28% of a docked window docks beside it. From 34% inwards it becomes a tab. In between it goes back, so that a small slip does not turn one into the other.

## Tabs

The tabs in the back lie below the backdrop, already at their size, so switching is instant. The row of tabs shows in a place of at least 240 by 160. In a smaller one, only the window in front shows, as a picture or an icon.

A tab follows the pointer along its row, and the others make room. More than 24 px above or below the row, it comes out and the window is dragged as a picture. The cross asks the app to close the window, so the app can still ask about unsaved work. The tab of an administrator window has no cross, because Windows does not let fractalWM ask that, and closing windows is more than the helper should be able to do.

## Administrator windows

They stay floating until the user turns on "Dock administrator windows". Then Windows asks for permission, and the helper copies itself to `C:\Program Files\fractalWM`, where only administrators can change it. It also adds a scheduled task, which is Windows' own way to start a program as administrator without asking each time. fractalWM starts that task, and the helper ends 10 seconds after the last fractalWM is gone.

fractalWM does everything itself first, and asks the helper only when Windows refuses. They talk through a named pipe. These rules keep the helper safe:

- **It trusts nothing it is told.** Any program of the user can ask it something, so being asked by fractalWM would prove nothing. What keeps the user safe is how little it can do: move, resize, maximise, restore and restack.
- **A request is seven numbers**, and one that makes no sense ends the conversation. It holds no text, file or command.
- **It only touches whole windows of apps.** Their dialogs only go down in the stack, together with their window. It never puts a window on top of everything, and leaves the place in the stack of one that is there alone.
- **It reads nothing**: no settings, no saved file and nothing from the folder of fractalWM.
- **It takes every DLL from Windows' own folder**, and needs none that Windows may not have. Windows looks for a missing one in folders that any program of the user can change.
- **Only this user, on this PC, can reach it**, and programs with fewer rights than normal, such as a page in a browser, can't.
- **It has its own version number**, which goes up when the helper changes. fractalWM does not use a helper with another number. It tells the user, who can choose the menu item again.
- **It is one user's.** Permission from another account would put the helper in that account, where it can't move this user's windows. The helper sees that and does nothing.

One risk stays. The file that asks for permission is next to fractalWM, where a harmful program of the user could replace it first. Windows would show the same question, because the file is not signed. Such a program can ask that question itself at any time, so it gains little. A certificate would solve it.

Turning it off, or removing fractalWM, asks for permission once more and takes the helper, its folder and its task away. fractalWM puts the administrator windows back after the user said yes, and then says that the helper can go. The helper waits for that, and stays when it does not come within 15 seconds. It also goes when it could not put a window back, for example because its task was turned off. That window then stays where it is. If the helper stays, or Windows keeps it, the menu item stays on, so that choosing it again takes the helper away. A helper that doesn't answer for a second counts as gone. fractalWM starts it again, and then puts the windows where they belong. If fractalWM is killed, the second copy uses the helper to put administrator windows back. When fractalWM lets go of such a window and the helper is not there, the place of the window stays in the saved file until the helper has put it back. The second copy tries that, and so does every next start.

## Updates

One minute after the start and then once a day, fractalWM asks GitHub for the address of its newest release, which ends in the version. Nothing else is read from the answer. Only three plain numbers that are higher than its own count as a new version.

The user hears about each version once. The menu shows it until it is installed, because a notice is easy to miss. A click on a notice opens the menu and does nothing else, because Windows does not say which notice was clicked. Opening the menu takes the notice away, which would cover it. The menu item downloads the installer from fractalWM's own page on GitHub, over a connection that Windows checks, and opens it. If the download fails or stops halfway, nothing is opened and a notice says so. The same notice comes when the installer stops before it ends fractalWM.

The installer is not signed, so whoever can publish a release on that page decides what runs. That is as it was when the user downloaded the file with a browser.

## Installer

One file, without questions. A small window shows the icon, what happens and a progress bar, and closes by itself. A person who opens it gets fractalWM running. An installation without a window leaves fractalWM as it was: it runs again only if it ran before.

## Look

fractalWM should feel like part of Windows, so it brings no colours or typeface of its own.

| Token | Value |
|---|---|
| Background | The user's own wallpaper |
| Accent, for the drop slot and the outline of the picture under the pointer | The user's Windows accent colour |
| Drop slot | Accent at 25%, with a 2 px outline |
| Picture outline | Accent, 3 px |
| Row of tabs | 30 px high, 4 px above the window, tabs up to 220 px wide |
| Cross on a tab | 20 px, on the tab in front and the one under the pointer, from 84 px wide |
| Name on a tile | Up to 3 lines, white, on the app's colour made darker so that white is easy to read |
| Row of tabs, light and dark | `#e8e8e8` and `#202020`, the tab in front `#ffffff` and `#3a3a3a` |
| Gap between windows | 8 px |
| Corners | 8 px, the same as Windows 11 |
| Motion | 240 ms, slowing down at the end |
| Own windows, light and dark | Windows' colours, and `#202020` with fields in `#2d2d2d` |
| Text | Windows' own menus, notices and dialogs. Tabs use the font of the menus |

Pixels here are before display scaling.

## What shows

| Always | One step away |
|---|---|
| The windows | Shortcuts, in the menu |
| Names on tiles, where they fit | The name of a picture or a tab, under the pointer |
| Pictures of windows that don't fit | Float all windows, in the menu |
| | Saved views, in the menu |
| | Start when I sign in, in the menu |
| | Dock administrator windows, in the menu |
| The icon by the clock | |
| Update to a new version, at the top of the menu, only when there is one | |
| A row of tabs, only where windows share a place | The cross on a tab in the back, under the pointer |
| How to begin, in a notice at the start, until something is docked | |
| The drop slot, only while dragging | |