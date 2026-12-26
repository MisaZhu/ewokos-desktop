---
name: finder
description: Browse EwokOS directories, inspect text/hex file previews, and launch installed packages in Finder (os.app.Finder / os.service.Finder).
---

# Finder (`@ewok/finder`)

## Entities
- **`os.service.Finder`** (`service/finderService.ts`): VFS directory listing (`listDir`), file reading (`readFile`), `package.json` / native ELF detection (`probePackage`), and launching (`launch`).
- **`os.widget.FinderBrowser`** (`widgets/browser/FinderBrowserWidget.tsx`): Embeddable file manager + QuickLook preview widget.
- **`os.app.Finder`** (`app/App.tsx`): Window shell hosting `<FinderBrowserWidget />`.
