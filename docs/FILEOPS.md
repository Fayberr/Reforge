# Explorer file work

File operations live in `reforge-shell::ops`. They run on the window's OLE STA through
`IFileOperation`, with the Explorer window as the owner. Windows supplies progress, conflicts,
errors and elevation UI. A progress sink records actual destination paths and operation errors;
cancellation is checked separately from `PerformOperations`' return value.

- Ctrl+C / Ctrl+X publish a shell `IDataObject` through `OleSetClipboard`, with CF_HDROP,
  Shell IDList Array and Preferred DropEffect. Formats are rendered before the process exits.
- Ctrl+V accepts Explorer's shell clipboard formats, honors copy/move and selects the completion
  paths. Completed moves report Performed DropEffect and Paste Succeeded to the source object.
- Delete requests the Recycle Bin. Shift+Delete omits recycling and keeps Windows confirmation UI.
- F2 opens a native EDIT over the name cell. Enter commits, Esc cancels; clicking the list commits.
- Ctrl+Shift+N creates a folder with Windows' localized default name and starts renaming it.
  The localized base comes from shell32 MUI resource 16888, rather than a bundled translation.
  Collisions use the base, then ` (2)`, ` (3)`, and so on. Windows handles races after the scan.
- External folder changes trigger a refresh through FindFirstChangeNotificationW. A 250 ms
  timer checks the notification handle without blocking; it does not scan unchanged folders.
  Refresh pauses while the native rename editor is active. Unsupported watches fall back to F5.
- Ctrl+click toggles; Shift+click and Shift+arrows extend a range; Ctrl+A selects all. Focus is
  independent from selection. Sort and F5 retain selected names and focus.
- Right click, Menu and Shift+F10 use the folder's real `IContextMenu`. The window forwards
  IContextMenu2/3 owner-drawn menu messages. Rename, NewFolder, paste and refresh canonical
  verbs are handled by this window, because those need its own editor or listing.

The focused selected row uses the existing measured drawing. Other selected rows use that fill
without an outline: this is an **unmeasured guess**, not a pixel-parity claim.

## Repeat the checks

On the Windows PC's invisible agent desktop, run the worker executable only in its own folder:

```text
reforge-explorer.exe --fileops-selftest C:\Users\user\AppData\Local\Temp\reforge-test\scratch
reforge-explorer.exe --render X:\.Development --out out.png --select Projects --compare ref.png
```

The selftest creates a unique child fixture, prints PASS or FAIL for each operation, verifies bytes,
actual completion paths, localized naming/collisions, clipboard formats/effects and menu item counts.
It checks only its own recycled item, returned by its deletion callback; it never enumerates or
empties the bin. Menu checks build/query/destroy menus without displaying or invoking them. The
shell selftest suppresses operation UI and restores the original clipboard. The window smoke
checks also exercise native EDIT Enter/Esc, Ctrl+Shift+N, F5, Ctrl+A, clipboard shortcuts and
notification-driven refresh. A permanent-delete confirmation check observes the test window's
own native shell dialog on the invisible agent desktop, chooses No and verifies retained bytes.
It never accepts a destructive confirmation or displays anything on the user desktop. Fixtures are
retained for inspection. Normal interactive operations keep Windows UI enabled.

Host unit tests exercise the same selection state and unique-name function. They cannot establish
Windows behavior or drawing parity. Run the render twice after uploading a new executable and
verify the upload hash. Record results and known gaps in your local experiment notes.
