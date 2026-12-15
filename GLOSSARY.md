# Glare

A Spotlight-style desktop launcher for Windows that opens a floating search surface for finding applications, files, settings, calculations, and system actions.

## Surface & Layout

**Bar**:
The floating glass search field summoned to enter a query.
_Avoid_: Search box, launcher screen, input window

**Panel**:
The glass surface attached to the **Bar** that displays the **List**, **Peek**, or streamed output.
_Avoid_: Dropdown, results window, popup

**List**:
The ordered collection of search results displayed inside the **Panel**, grouped under **Section Headers**.
_Avoid_: Results menu, feed

**Section Header**:
A non-selectable label inside the **List** that names the group of results below it, such as Top Hit, Applications, or Documents.
_Avoid_: Category, category row, group header

**Liquid Glass**:
A translucent material that blurs and refracts the content behind the **Bar** and **Panel** with specular edge highlights.
_Avoid_: Frosted blur, acrylic, transparency

**Frozen Glass**:
The **Bar**'s **Liquid Glass** made from one picture of what was behind it when it opened (or was dragged), so the Bar itself always shows up in screenshots.
_Avoid_: Snapshot mode, static blur

**Live Glass**:
**Liquid Glass** that follows what is behind it while it is on screen; only the settings window has it, which keeps that window out of screenshots except while **Snipping**.
_Avoid_: Live backdrop, real-time blur

**Snipping**:
The time a screenshot tool (Snipping Tool, ShareX, Greenshot, Lightshot) has focus after being started over Glare: the **Bar** stays open for it, and the settings window shows itself to captures.
_Avoid_: Capture mode, screenshot mode

**Look**:
A complete visual configuration covering dimensions, typography, glass optics, colors, motion, mouse behavior, positioning, and layout era.
_Avoid_: Theme, skin, style

**Profile**:
A user-named **Look** saved for manual selection or automatic switching by appearance, power state, or monitor.
_Avoid_: Layout preset, theme slot

**Preset**:
A built-in **Look** template, including classic macOS Spotlight layouts, that can be loaded into a **Profile**.
_Avoid_: Default profile, built-in theme

**Selection**:
The one result in the **List** that Enter acts on, moved only by the keyboard or a click.
_Avoid_: Highlight, focus, current row

**Hover Highlight**:
The lighter fill under the mouse pointer on a row of the **List**; it is never the **Selection** and never moves it.
_Avoid_: Hover selection, mouse focus

**Selection Echo**:
The display inside the **Bar** showing the **Selection**'s name and kind while navigating the **List**, while preserving the user's typed text underneath.
_Avoid_: Autocomplete preview, bar mirror

**Inline Answer**:
The evaluated result shown directly after the typed expression inside the **Bar** for math, date, or unit queries.
_Avoid_: Calculator hint, live preview

**Ghost Completion**:
Faint suggested text after the caret inside the **Bar** that can be accepted into the query.
_Avoid_: Placeholder, inline hint

**Peek**:
An enlarged preview of the selected result shown on demand without opening it.
_Avoid_: Quick preview, detail view

**Action Menu**:
The secondary list of alternative operations available for the currently selected result.
_Avoid_: Context menu, sub-actions

## Search & Execution

**Provider**:
A source that supplies candidate results for a query, such as applications, files, settings, math, clipboard history, or system actions.
_Avoid_: Plugin, backend, source module

**Top Hit**:
The single highest-confidence result promoted to the first section of the **List**.
_Avoid_: Best match, pinned result

**Explicit Command**:
A result that directly matches a deliberate system or tool command typed by the user and outranks learned guesses.
_Avoid_: Direct action, keyword trigger

**Committed Enter**:
An activation request issued while the latest typed characters are still being searched, which waits for up-to-date results before acting so the intended item opens.
_Avoid_: Fast enter, queued launch, delayed enter

**Learning**:
Adaptive ranking based on which results the user selects for specific typed prefixes, launch frequency, and time of day.
_Avoid_: Personalization, AI ranking

**Prewarm**:
Background preparation of likely applications' files into system cache ahead of activation without starting the applications.
_Avoid_: Prelaunch, background boot

**Hot Query Cache**:
An in-memory cache of local results, icons, and open-window targets preloaded for the user's most frequent queries and prefixes.
_Avoid_: Answer preload, recent cache

**Local Index**:
Glare's persisted catalog of fast sources and bounded user-folder file names, refreshed once at startup for instant searches without continuous background crawling.
_Avoid_: File crawler, desktop indexer

**Boot Snapshot**:
The saved copy of the **Local Index** loaded immediately when Glare starts so searching works before the startup refresh pass finishes.
_Avoid_: Startup cache, cold dump

**Local App Link**:
The way another program on the same PC asks Glare to start its local AI, without any network connection.
_Avoid_: API, server, plugin, IPC endpoint

## Reliability & Lifecycle

**Display Auto-Fit**:
Automatic sizing and positioning of the **Bar** and **Panel** to each monitor's work area, prioritizing a wide **Bar** while preventing the **List** from extending off-screen.
_Avoid_: Responsive mode, screen clamp

**Tier**:
The visual and compute quality level chosen for the host machine's capability, ranging from full refraction with colour fringes to the cheapest glass (the lowest also keeps the settings window's glass still).
_Avoid_: Performance mode, quality preset

**Graphics Level**:
The highest rendering capability the machine has proven it can run without crashing, stepped down automatically after graphics failures.
_Avoid_: Fallback tier, driver mode

**Emergency Fallback**:
A minimal, dependency-free rendering mode used whenever normal accelerated or software graphics cannot initialize, guaranteeing the **Bar** still appears.
_Avoid_: Safe mode, crash UI

**Startup Registration**:
Glare's sign-in launch entry synchronized with Windows Task Manager so enabling or disabling it in either place stays consistent.
_Avoid_: Autostart, boot hook

**Quiet Start**:
How Glare starts at sign-in: only the tray icon, hotkey and an answering window at first, with the heavier preparation held back until the PC has settled.
_Avoid_: Lazy boot, delayed start

**Fresh Environment**:
The PATH and variables Windows would give a new sign-in right now, which every app opened from Glare receives.
_Avoid_: Refreshed app, reloaded paths

**Crash Report**:
A diagnostic summary generated on a fatal crash or contained failure identifying the failing location, module, hardware, and recent activity.
_Avoid_: Error log, dump note
