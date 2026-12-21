# Violet Agent (Mac) design spec for a React + CSS recreation

## 0. Sources and how to read this spec

- **Source used.** Everything comes from the private branch at `/Users/xlab/Developer/VioletOS/companion/mac/VioletAgent/`, abbreviated `MAC/` below. Its HEAD is `0b23070d…`.
- **This is the exact build that is installed.** VERIFIED: the installed `/Applications/Violet Agent.app/Contents/Info.plist` says `VioletSourceCommit = 0b23070dde723306ecc7a61859d184f710fab2d7`, version 1.4.12 (31). That is the private HEAD (`git rev-list --count 0b23070..HEAD` = 0).
- **The upstream submodule is different.** `/Users/xlab/dev/xlab/violetos-dev/VioletOS` at 3ffe268b has an older UI. VERIFIED by diff and grep:
  - It has no `GamesPage.swift` and no `ExternalWorkspace.swift`. So it has no Games, no "Hide chat", no "Quick start", no "Show source" and no "VioletOS source is ready".
  - It has no "Shop" and no "Have a Violet?" banner.
  - Its sidebar says "Your apps", not "Apps".
  - Its `Style.swift` reads `look` and `texture` from defaults and has a `Texture` grain overlay. In Studio, its dark `Pill` is a grey tile.
  - The private branch forces the Studio look (`Style.swift:293 let l = Look.studio`). Its dark `Pill` is the solid key colour: white in dark mode, which is why "Connect it" is white.
  - **Use the private branch.**
- **The screenshots folder shows an old layout.** The images in `companion/mac/screenshots/` show an "Agent | Violet phone" segmented control and a "You / ChatGPT · signed in" footer. Current code has neither (VERIFIED by viewing `studio-dark-apps.png` and `studio-dark-done.png` against `Sidebar.swift`). Use them only for tone; the studio-dark ground there reads as near-black #0b0b0b.
- **Dead code.** `PhoneAppsView.swift` and `PhoneMirrorView.swift` are never used in the window. VERIFIED: nothing creates `PhoneAppsView`; `PhoneMirrorView` is only used inside `PhoneAppsView.swift:381`. Ignore them.
- **Tags.** [V] means read in code. [I] means inferred.
- **Units.** All sizes are SwiftUI points = CSS px.

---

## 1. Global tokens

### 1.1 Which look is active
- **The look is always Studio.** `Look.current` is Studio, hard-coded at `Style.swift:293` [V].
- **The ground is "aluminium" by default.** In code, `Theme.current == .aluminium` gives `palette == nil` (`Style.swift:295, 388`) [V]. So every colour below is the Studio + aluminium pair.
- **Appearance default.** `@AppStorage("appearance") = .system`, so it follows the OS (`AgentWindow.swift:11`) [V]. The choices are System, Light and Dark, with symbols `circle.lefthalf.filled`, `sun.max` and `moon` (`Style.swift:260-267`).
- **How colours are written.** Colours are mostly ink at an alpha, never a grey hex (`Style.swift:38`). Keep alpha semantics in CSS. The composite hex values below are only for checking.

### 1.2 Colours (Studio + aluminium) — `Style.swift:27-87` [V]

| Token | Light | Dark | Dark composite on #0b0b0b | Used for |
|---|---|---|---|---|
| `ground` | #ffffff | **#0b0b0b** | — | page background (`:27`) |
| `side` | #ffffff | **#0b0b0b** | — | sidebar and Preview panel (`:37`); same as ground in Studio |
| `raised` | #f0f0f0 | **#1c1c1c** | — | composer, banner, cards (`:29`) |
| `fill` | rgba(0,0,0,.059) | rgba(255,255,255,.10) | #232323 | pills and round keys at rest, user bubble (`:31`) |
| `fillHover` | rgba(0,0,0,.09) | rgba(255,255,255,.14) | #2d2d2d | (`:33`) |
| `fillSelected` | rgba(0,0,0,.059) | rgba(255,255,255,.10) | #232323 | selected sidebar row (`:35`); equals `fill` in Studio |
| `hoverTint` | rgba(0,0,0,.035) | rgba(255,255,255,.055) | #181818 | Studio hover, laid over whatever is there (`:49`) |
| `chosenTile` | rgba(0,0,0,.12) | rgba(255,255,255,.17) | ≈#343434 | chosen filter, "Needs you" (`:79`) |
| `ink` | #000000 | **#ebebeb** | — | text (`:39`) |
| `inkSoft` | rgba(0,0,0,.56) | rgba(255,255,255,.60) | ≈#9d9d9d | secondary text, icons on round keys (`:40`) |
| `inkFaint` | rgba(0,0,0,.44) | rgba(255,255,255,.42) | ≈#727272 | tertiary text (`:41`) |
| `line` | rgba(0,0,0,.06) | rgba(255,255,255,.10) | #232323 | 1px hairlines (`:42`) |
| `edge` | transparent | transparent | — | outlines are off in Studio (`:51`) |
| `key` | #000000 | **#ffffff** | — | the one solid key: send, dark Pill (`:44`) |
| `onKey` | #ffffff | white 0.08 ≈ #141414 | — | text and icons on a key (`:46`); see note below |
| `live` / `onLive` | = key / onKey | = key / onKey | — | talk key and live dots; KeyTone black (`:59-61`, `:318-333`) |
| `problemTile` | #f9dbd7 | #3a1d1b | — | warning tiles (`:83`) |
| `problemInk` | #b3261e | #ff9b91 | — | (`:85`) |
| Phone bezel | white .06 = #0f0f0f | same | — | `Emulator.swift:6050` |
| Phone screen background | white .09 = #171717 | same | — | `Emulator.swift:6056` |

Other KeyTone choices, available in Settings: red #b8291f and orange #ec5b24 (`Style.swift:326-327`). Other grounds (sage, paper, mist, olive, slate, graphite, felt, night) are listed with exact hex pairs at `Style.swift:389-397`. They are only needed if you build the Look settings.

[I] `NSColor(white:)` is in the gamma-2.2 grey colour space, so `onKey` dark (white 0.08) may render nearer #0d0d0d than #141414. Use #141414.

```css
:root, [data-theme="light"] {
  --ground:#fff; --side:#fff; --raised:#f0f0f0;
  --fill:rgb(0 0 0/.059); --fill-hover:rgb(0 0 0/.09); --fill-selected:rgb(0 0 0/.059);
  --hover-tint:rgb(0 0 0/.035); --chosen-tile:rgb(0 0 0/.12);
  --ink:#000; --ink-soft:rgb(0 0 0/.56); --ink-faint:rgb(0 0 0/.44); --line:rgb(0 0 0/.06);
  --key:#000; --on-key:#fff; --problem-tile:#f9dbd7; --problem-ink:#b3261e;
}
[data-theme="dark"] {
  --ground:#0b0b0b; --side:#0b0b0b; --raised:#1c1c1c;
  --fill:rgb(255 255 255/.10); --fill-hover:rgb(255 255 255/.14); --fill-selected:rgb(255 255 255/.10);
  --hover-tint:rgb(255 255 255/.055); --chosen-tile:rgb(255 255 255/.17);
  --ink:#ebebeb; --ink-soft:rgb(255 255 255/.60); --ink-faint:rgb(255 255 255/.42); --line:rgb(255 255 255/.10);
  --key:#fff; --on-key:#141414; --problem-tile:#3a1d1b; --problem-ink:#ff9b91;
}
:root { --bezel:#0f0f0f; --screen-bg:#171717; --column:700px; --text-inset:18px; }
```

### 1.3 Typography
- **Body text: SF Pro, regular.** `Violet.text(size)` is `.system(size, .regular)` (`Style.swift:108`) [V].
- **Display text: SF Pro Rounded Light.** `Violet.display(size)` gives SF Pro Rounded **Light** in Studio, which is always on (`Style.swift:110-113`) [V]. Space Grotesk Light is only used by non-Studio looks, so it is unused in practice.
- **Bundled font files** (`MAC/Fonts/`) [V], read from their name tables:

  | File | Family name | PostScript name | Licence |
  |---|---|---|---|
  | `Inter-Light.ttf` | "Violet Inter" | `VioletInter-Light` | SIL OFL 1.1 (`Inter-OFL.txt`) |
  | `Inter-Medium.ttf` | "Violet Inter" | `VioletInter-Medium` | SIL OFL 1.1 |
  | `Inter-Regular.ttf` | "Violet Inter" | `VioletInter-Regular` | SIL OFL 1.1 |
  | `SpaceGrotesk-Light.ttf` | "Space Grotesk" | `SpaceGrotesk-Light` | SIL OFL 1.1 (`SpaceGrotesk-OFL.txt`); also `companion/mac/THIRD_PARTY_NOTICES.txt:18-21` |

  - Inter is a renamed copy and is used only by `WhatsNewView.swift:82-127`.
  - Neither OFL file declares a Reserved Font Name.
  - All four can be served as web fonts if the OFL text ships alongside them and the fonts are not sold on their own [I, standard OFL terms].
- **SF Pro and SF Pro Rounded cannot be redistributed.** Use font stacks instead. `taste/studio/index.html` already names the swaps: "SF Pro Text → Inter 400; SF Pro Rounded Light → Nunito 300".

```css
--font-text: -apple-system, BlinkMacSystemFont, "SF Pro Text", "Violet Inter", "Inter", system-ui, sans-serif;
--font-display: ui-rounded, "SF Pro Rounded", "Nunito", "Violet Inter", system-ui, sans-serif; /* weight 300 */
```

[I] `ui-rounded` only works in Safari. Chrome needs a Nunito 300 web font (OFL) to keep the rounded feel.

**Type scale used by the window** [V]. Weights: regular is 400, medium 500, semibold 600. Line-height is roughly 1.2 for SF [I].

| Use | Size / weight | Colour | Source |
|---|---|---|---|
| Home headline "What should we build?" | display 42 Light. Drops to 34 / 28 / 23 when the content width is under 460 / 375 / 310. Tracking −1% of size. Single line, can shrink to 80% | ink | `AgentView.swift:140,152-157` |
| Page titles (Apps, Games, Missions, Look) | display 34, tracking −0.34 | ink | `BuilderView.swift:399`, `GamesPage.swift:33`, `Missions.swift:204` |
| Sidebar rows | text 13.5 | ink | `Sidebar.swift:1459` |
| Sidebar subtitles and build stage | 11.5 | inkFaint | `:1360,1419` |
| Section heading "Chats" | 12 medium | inkSoft | `:1258-1260` |
| Composer input | 15.5 | ink; inkSoft italic while dictating | `Composer.swift:186-188` |
| Pills (Studio) | 14 (13 outside Studio) | ink; onKey on dark pills | `Style.swift:155,159` |
| GlassPill ("Hide chat", "Quick start") | 13 | ink | `AgentWindow.swift:62` |
| Chips | 13.5 | ink | `AgentView.swift:201` |
| Model pill | 13.5 (model name in inkSoft) | ink | `Composer.swift:801,531` |
| Banner title | 15 medium | ink | `Sidebar.swift:1724` |
| Preview title / subtitle | 15 semibold / 12 | ink / inkSoft | `Emulator.swift:5265-5266` |
| Home / Screenshot labels | 12 medium; icon 16 medium | inkSoft | `EmulatorControlsView.swift:257-260` |
| Note under the chips | 12.5 | inkSoft (hint) or inkFaint (who answers) | `AgentView.swift:175,179` |
| Agent reply / your message | 15.5 with +5 line spacing / 15 with +3 | ink | `AgentView.swift:997, 866-868` |

[I] SF tracking for the CSS port, from Apple's size tables: 11px +0.06, 12px 0, 13px −0.08, 14px −0.15, 15px −0.23, 17px −0.43.

### 1.4 Radii
All are "continuous" (squircle) corners unless noted. Plain `border-radius` is a good-enough approximation [I].

| What | Radius | Source |
|---|---|---|
| Composer | 28 | `Style.swift:66` |
| Card | 24 | `:64` |
| Bubble | 22 | `:65` |
| Tile | 18 | `:68` |
| Pill (Studio) | `round(height × 0.3)`: h28→8, 30→9, 32→10, 34→10, 36→11, 40→12, 44→13 | `Style.swift:183` |
| GlassPill | capsule | `AgentWindow.swift:67` |
| `Violet.pill` used directly (badges, filters) | 10 | `Style.swift:74` |
| Round keys | circle | `Style.swift:87` |
| Sidebar row, selected and hover | 11 | `Sidebar.swift:1466,1500` |
| Model pill | 10 | `Composer.swift:806` |
| Menu rows | 12 | `AgentWindow.swift:88` |
| Connect banner | 16 (plain, not continuous) | `Sidebar.swift:1738` |
| Mission card | 16 | `Missions.swift:335` |
| Attachment menu | 15 | `Composer.swift:88` |
| Problem and fallback banners | 10 | `EmulatorControlsView.swift:180` |
| Text-entry row | 10 | `:223` |
| "Review & Send" | 12 | `Emulator.swift:5450` |
| Phone body | `0.13 × phoneWidth` | `Emulator.swift:6050` |
| Phone screen clip | `0.11 × phoneWidth` | `Emulator.swift:6131` |
| Poster tiles | 13 | `BuilderView.swift:~793` |
| QR tile | 28 | `AgentWindow.swift:332` |

### 1.5 Spacing constants [V]
- `Violet.column = 700`: maximum chat and page column (`Style.swift:88`).
- `textInset = 18` (`Composer.swift:13`).
- Phi spacing scale: 8, 13, 21, 34, 55, 89 (`BuilderView.swift:216-225`).
- Window top bar is **52** tall (`Sidebar.swift:545`). The window uses a unified toolbar so macOS centres the traffic lights in that 52 band (`Style.swift:335-369`).
- Composer side margin is 60 when the main width is at least 500, otherwise 20 (`AgentView.swift:135`).

### 1.6 Borders and shadows [V]
- **Studio has no shadows and no outlines.**
  - `glass()` does nothing in Studio (`Style.swift:216-218`).
  - Composer shadows exist only in the Liquid look (`Composer.swift:252-253`).
  - `edge` is transparent.
- **Hairlines that remain:**
  - sidebar right edge: 1px `line` (`Sidebar.swift:1313`);
  - Preview panel left edge: 1px `line` (`Emulator.swift:5333`);
  - phone body stroke: 1px `line`, or 1.5px `live` when the screen has keyboard focus (`Emulator.swift:6053`);
  - menu divider: 1px `line` (`Composer.swift:620`).
- **Popovers and menus.** The attachment menu has shadow `rgba(0,0,0,.14) 0 4px 14px` and a 1px `line` stroke (`Composer.swift:89-90`). Use a native-like popover with radius 14 (`Preview.swift:700-702`, mock).
- **Composer drop target.** Dashed stroke, 1.5px, dash 5/4, `ink` at 50% while dragging (`Composer.swift:242-243`).

### 1.7 Motion — `Style.swift:90-104` [V]

| Name | SwiftUI | Framer Motion (mass 1) [I] | CSS approximation [I] |
|---|---|---|---|
| `spring` (default) | spring response .36, damping 1 | stiffness 305, damping 34.9 | `450ms linear(0,.186,.466,.682,.821,.903,.949,.973,.986,.993,1)` |
| `glide` (panels, sidebar, composer) | .55 / .9 | stiffness 130.5, damping 20.6 | `700ms linear(0,.199,.504,.736,.876,.949,.983,.996,1.001,1.0015,1)` |
| `lift` (your message leaving) | .42 / .82 | stiffness 224, damping 24.5 | — |
| `resolve` (words out of blur) | .5 / 1.15 | stiffness 158, damping 28.9 | — |
| `hover` (fill fading in) | timing .25 s | — | `250ms cubic-bezier(.16,1,.3,1)` |
| `press` | timing .16 s | — | `160ms cubic-bezier(.22,1,.36,1)` |

Other motion [V]:
- **Resolve transition:** blur 2.5px plus opacity 0, going to blur 0 and opacity 1 (`Style.swift:231-245`).
- **Lift transition:** y +26, scale .94 anchored bottom-right, opacity 0 (`:252-257`).
- **Cross-fades:**
  - home ↔ thread: easeOut 0.16 s (`AgentView.swift:69`);
  - page or tab change: easeOut 0.18 s (`Sidebar.swift:536-537`).
- **Press scales:**
  - Pill .985 (Studio);
  - RoundKey and PanelKey .94;
  - ActionKey, MicKey, MuteKey .92;
  - GlassPill .97;
  - SidebarRow .98;
  - ComposerQuietKey .985;
  - mission filters .97.

### 1.8 Shared button styles with states [V]

| Style | At rest | Hover | Pressed | Disabled | Source |
|---|---|---|---|---|---|
| **Pill `.plain`** (Studio), height h (default 28), padding-x 16, radius round(.3h), font 14 | bg `fill`, ink | `fill` plus a `hover-tint` layer, animated with `hover` | scale .985 | opacity .4 | `Style.swift:137-194` |
| **Pill `.dark`** | bg `key` (white in dark), text `on-key` | key at 86% opacity | .985 | .4 | `:190` |
| **Pill `.raised`** | bg `raised`, no stroke in Studio | plus `hover-tint` | .985 | .4 | `:189` |
| **GlassPill**: height 30, padding-x 14, capsule, font 13, ink | macOS 26+: `raised` at 55% under Liquid Glass (`.regular.interactive()`). Web [I]: `background: rgb(28 28 28/.55); backdrop-filter: blur(16px) saturate(1.5); box-shadow: inset 0 .5px 0 rgb(255 255 255/.18)` | system glass highlight [I] | .97 | — | `AgentWindow.swift:54-78` |
| **RoundKey** (dark:false), size s (28/30/32), circle | bg `fill`, icon `ink-soft` at 0.44·s, semibold | **no hover state** | .94 | — | `Style.swift:197-211` |
| **PanelKey** (phone toggle), 30, circle, icon 13 semibold | `fill` + `ink-soft`; when the panel is open: `fill-selected` + `ink` (in Studio only the icon colour changes) | none | .94 | — | `Sidebar.swift:1477-1489` |
| **SidebarRow** | transparent | `hover-tint`, radius 11 | .98 | — | `Sidebar.swift:1492-1507` |
| **ComposerQuietKey** (model pill), height 32, padding-x 11, radius 10, 13.5 | transparent | `fill` | `fill` + .985 | .4 | `Composer.swift:793-818` |
| **ActionKey** (send/voice), 32 circle, icon 14 semibold | `key` / `on-key` | — | .92 | — | `Composer.swift:458-472` |
| **MicKey**, 32 circle, mic 14 medium | `fill` / `ink-soft`; while dictating `key` / `on-key` | — | .92 | — | `:491-504` |
| **MenuRow** | transparent | `fill`, radius 12 | `fill` | — | `AgentWindow.swift:81-93` |

---

## 2. Window layout

```
┌──────────────── window (default 980×760, min 760×560 with chat) ─────────────────────────┐
│ SIDEBAR 248      │ MAIN (flex)                                         │ PREVIEW 340       │
│ ●●● (macOS)  [⊟] │ [Hide chat]                               [▯] ←top bar 52            │
│ ✎ New chat       │                                                     │ Preview      ⋯ ⊐ │
│ ⚑ Missions       │        (Have a Violet?  [Connect it]  ×)  top 58    │ On this Mac       │
│ ⊞ Apps        n  │                      (ring 112)                     │ ┌─────────────┐   │
│ 🎮 Games         │               What should we build?                 │ │ phone frame │   │
│ Chats            │        ┌──────── composer r28 ────────┐             │ │ 720×1600    │   │
│  …history…       │        │ +            ChatGPT GPT-6.2 Sol ⌄  🎤 ↑ │ │ └─────────────┘   │
│ ▯ Violet         │        └──────────────────────────────┘             │ ⌂ Home  ◉ Screenshot│
│ 🛍 Shop          │   [⚒ Build an app] [▣ Improve the OS] [⛨ Strengthen…]│                   │
│ ⚙ Settings       │              small grey note                        │                   │
└──────────────────┴─────────────────────────────────────────────────────┴───────────────────┘
```

### 2.1 Sizes [V]

| What | Value | Source |
|---|---|---|
| Window default size | 980 × 760 (`.hiddenTitleBar`, resizes down to the content minimum) | `VioletAgentApp.swift:83` |
| Minimum width with chat shown | 760 | `Sidebar.swift:408` |
| Minimum width with chat hidden | 588 with sidebar, 340 without | `Sidebar.swift:408` |
| Minimum height | 560 | `AgentWindow.swift:24` |
| Sidebar | fixed 248, background `side`, 1px `line` on its right. Collapsed means removed (width 0), not a rail. Slides in from the leading edge with `glide` | `Sidebar.swift:1310-1313, 504, 864` |
| Preview panel | fixed 340, no min/max, no resize handle. Background `side`, 1px `line` on its left. Laid over the window's right edge at full height, including the 52 band | `Emulator.swift:5330-5333`, `Sidebar.swift:525-535` |
| Panel transition | `.move(edge: .trailing)` + opacity, `glide` | `Sidebar.swift:525-535` |
| Main area when the panel is shown | `padding-right: 340`, animated with `glide`, so nothing is pushed off the window | `Sidebar.swift:520-522` |
| Breakpoint `fitsBothPanels` | window width ≥ **1008** (= 248 + 340 + 420 of chat) | `Sidebar.swift:404, 411-413` |

### 2.2 Visibility logic — `Sidebar.swift:157-168` [V]

```js
chatCollapsed = workspace.chatHidden && tab==='agent' && (place==='current' || place.startsWith('chat'))
panelShown    = !chatCollapsed && phonePanel && tab==='agent' && place!=='settings' && place!=='buyViolet'
                && (fitsBothPanels || !sidebar || previewRequested)
sidebarShown  = sidebar && (chatCollapsed || fitsBothPanels || !panelShown)
```

- **Width ≥ 1008:** the sidebar and the Preview panel are both shown.
- **Width < 1008:** Preview opens only when asked for explicitly (`previewRequested`), and then **the sidebar is hidden in its place**. Things that ask for Preview: the phone key, New chat (`Sidebar.swift:1166`; `Onboarding.swift:96`), installing something, opening an app.
- **Showing the sidebar in a narrow window** (`toggle()`, `Sidebar.swift:862-868`) clears `previewRequested`, so the panel hides again.
- **Startup** (`:428-439`) calls `preparePreview()`. That sets `phonePanel = true` without `previewRequested`, so the panel is visible at startup only when the window is wide or the sidebar is off. It also starts the emulator if it is off (`:200-203`).
- **A build starting** also calls `preparePreview()` (`:427`).
- **Settings and Shop** hide the panel and the phone key.
- **The Violet tab** (`tab == .phone`) hides the panel; the phone itself is the page there.

### 2.3 Toggles and shortcuts [V]

| Control | Where | Action |
|---|---|---|
| `sidebar.left`, RoundKey 28 | right end of the sidebar's 52 header (`Sidebar.swift:1219-1227`) | Hide the sidebar, ⌃⌘S |
| `sidebar.left` + `square.and.pencil`, RoundKey 30, 6 apart | top bar when the sidebar is hidden, `padding-left: 88` to clear the traffic lights (`:562-574`) | Show the sidebar ⌃⌘S; New chat ⌘N |
| "Hide chat" / "Show chat" GlassPill, icon `bubble.left` | top bar, only on the Agent tab at the current chat or a chat (`:575-586`) | Toggles `workspace.chatHidden` (⌃⌘C). Hiding also starts and opens Preview. The value persists in defaults `chatHidden` |
| `iphone` PanelKey 30 | top bar, right end (`:589-596`) | Show or hide Preview. Hiding clears `previewRequested` and `phonePanel` |
| `sidebar.right` RoundKey 28 | Preview header (`Emulator.swift:5289-5292`) | Hide Preview. Its tooltip says "⌘3", but **no ⌘3 shortcut is bound**: grep finds only these `keyboardShortcut` calls: ⌃⌘S, ⌘N, ⌃⌘C |

### 2.4 "Hide chat" mode — `externalPreview`, `Sidebar.swift:607-644` [V]
- The main area shows only the Preview panel (`PhonePanel`, still 340 wide) starting at `padding-top: 52`. Below it is the source-status block (§3.10).
- The Mac window then resizes itself to **340** (no sidebar) or **588** (sidebar + 340). It keeps its right edge fixed and restores the previous width when the chat is shown again (`PreviewWindowFit`, `Sidebar.swift:1746-1782`).
- The panel's close button means "show chat" in this mode.
- The top-bar phone key is hidden.
- Web equivalent: collapse the main column and do not resize the browser window.

### 2.5 Top bar — `Sidebar.swift:542-598` [V]
- Overlaid on top of the main area only, not over the sidebar or the panel.
- `height: 52; padding: 0 12px; gap: 8px`.
- Children: [optional sidebar and new-chat keys] [Hide chat pill] [spacer, min 8] [phone key].
- Background in Studio has no material. It is a 62-tall gradient from `ground` to `ground` at 40% (top to bottom), masked opaque over 0–45% and fading to clear at 100%. It does not take clicks.
- Pills are 30 tall, so they are centred at y = 26.

[I] Traffic lights: macOS draws them centred in the 52 band, about 20px from the left. For the web, either leave 88px of empty space or draw 12px dots 8px apart: #ff5f57, #febc2e, #28c840.

---

## 3. Components

### 3.1 Sidebar — `Sidebar.swift:1216-1313` [V]
- **Container:** `width: 248; padding: 0 10px 10px; background: var(--side); border-right: 1px solid var(--line)`. Children stack with no gap.
- **Header row:** height 52. A spacer, then the `sidebar.left` RoundKey 28 at the right edge (circle `fill`, icon about 12.3 semibold `ink-soft`).
- **Row** (`row()`, `:1450-1473`):
  - `display: flex; gap: 10px; padding: 8px 12px; font: 13.5px; color: ink; width: 100%`, about 32 tall;
  - icon box 16 wide (SF Symbol at 13 or 12.5);
  - selected: background `fill-selected`, radius 11, applied only if `tab` matches the row's destination;
  - hover: `hover-tint`, radius 11;
  - pressed: scale .98;
  - text starts 48px from the sidebar's left edge.
- **Top rows, in order:**

  | Row | Icon | Notes |
  |---|---|---|
  | New chat | `square.and.pencil`, 13 | ⌘N |
  | Missions | `flag`, 12.5 | |
  | Apps | `square.grid.2x2`, 12.5 | trailing count of your builds, 12 tabular, `ink-faint` |
  | Games | `gamecontroller`, 12.5 | |

- **Pinned builds** (only while some exist, `:1347-1392`): the app name, a `BuilderGlyph` and a 3px progress capsule. The glyph is a 20px building ring, a checkmark, a "Needs you" badge (11pt, height 18, `chosen-tile`) or a pause icon (`:1541-1555`).
- **"Chats" heading:** 12 medium `ink-soft`, height 24, padding-left 12, padding-top 12 (`:1258-1262`).
- **Chat history:** a scroll area with 6px top and bottom margins, rows 2 apart.
  - Each row has a title (13.5, one line) and a subtitle (11.5 `ink-faint`, "Now" or a relative date with an optional "Mission · " prefix), 2 apart. An optional `flag` 10.5 sits at the trailing end.
  - Edges fade over 22px (gradient of `side` plus 38% material) only while content is clipped (`:1396-1447`).
  - Right-click menu: Rename, Delete chat.
- **Footer**, pinned to the bottom:
  - optional update item and local-models item;
  - **Violet** (`iphone`, 13), selected when `tab === 'phone'`;
  - **Shop** (`bag`, 13), only when `showBuyViolet`; fades in;
  - **Settings** (`gearshape`, 13).

### 3.2 "Have a Violet?" banner — `Sidebar.swift:1717-1743`; placement `:679-684` [V]
- **Placement:** a top inset of the current-chat page. Width = min(700, mainWidth − 48), centred, `margin-top: 58`. It pushes the home content down.
- **Shown when** onboarding is done, the banner has not been dismissed and no handset is paired (`Onboarding.swift:77-79`).
- **Layout:** `display: flex; gap: 12px; padding: 10px 10px 10px 16px; background: var(--raised); border-radius: 16px`, about 48 tall.
- **Children:**
  - `iphone` 16 `ink`, in a 22-wide box;
  - "Have a Violet?" 15 medium;
  - spacer (min 8);
  - **"Connect it"**: Pill `.dark`, height 28, radius 8, padding-x 16, 14px, white background with #141414 text in dark mode. It switches to the Violet tab (pairing);
  - close: `xmark` 12 semibold `ink-soft` in a 28×28 hit box, no background. Dismissing is remembered and animated with `spring`.

### 3.3 Home view — `AgentView.swift:137-206` [V]
- **Column:**
  - `side = W < 500 ? 20 : 60`;
  - `contentWidth = min(W, 700 + 2·side) − 2·side`;
  - content is centred, max width 700.
- **Vertical stack:**
  1. top spacer = `max(60, 0.15 × height)`;
  2. **ring** 112×112 (§3.4);
  3. 6px gap;
  4. **headline** "What should we build?" (§1.3);
  5. 26px gap;
  6. **composer** (§3.5);
  7. 16px gap;
  8. **chips** in a row with gap 8. When they don't fit horizontally they become a column with gap 8;
  9. **note line**, 18px above (§3.3.1);
  10. bottom spacer.
- **Chips** (`ChatSendRouter.swift:97-119`): Pill `.plain` height 36, radius 11, padding-x 16, label 13.5 (icon + text), `fill` background.

  | Chip | Icon |
  |---|---|
  | "Build an app" | `hammer` |
  | "Improve the OS" | `cpu` |
  | "Strengthen the security" | `shield` |

  - Disabled (opacity .4) when the chat is read-only, voice chat is on, or no missions handler is set.
  - Clicking one posts a mission catalogue question into the chat.

#### 3.3.1 Note line (first match wins) [V]
1. Send feedback after a failure: 13 medium `ink`, top 14.
2. Otherwise, if composing is allowed, the chat notice; if not, the compose hint. 12.5 `ink-soft`, centred, top 18.
3. Otherwise, who answers: "ChatGPT answers from this Mac, on your plan." or "Inkling answers from this Mac." 12.5 `ink-faint`. Only when no phone is saved (`MacLocalChat.swift:50-52`; `AgentState.swift:575`).
4. Optionally a fix button: Pill dark, height 34, top 10.

### 3.4 Particle ring — `Ring.swift:8-266` [V], port-ready
- **Grains:** 306 main + 216 "extra". Generated by mulberry32 seeded with `points·7+3 = 633`.
- **Colour:** `ink`. **Home size:** 112.
- **Home mode** (`AgentView.swift:795-822`):
  - `idle`;
  - `listen` while dictating, and for 1 s after each keystroke;
  - every keystroke pushes a level of `0.18 + random·0.12` (`Ring.swift:252-257`);
  - `keepMoving` is true, so the home ring never pauses.
- **Frame rate:** 30 fps when idle or when the side is ≤ 44, otherwise 60 fps (`:213-215`). Pause while the page is hidden (`:221`).
- **Grain size factor `fine`:** side ≤ 44 ? (idle ? .8 : .72) : min(1, .8 + .2·(side−44)/46). At 112 it is 1 (`:237`).
- **Where other modes appear:**
  - `load` in white at 64: "Starting VioletOS" in Preview;
  - `build` at 56: "Building the app";
  - `build` at 20: sidebar build rows.

```js
const TAU = Math.PI * 2;
export class RingEngine {           // modes: idle|listen|think|speak|build|load
  constructor(points = 90) {
    Object.assign(this, { mode:'idle', level:0, eased:0, spin:0, acc:0, t:0, thinkMix:0, idleMix:1,
      spinRate:.2, joinMix:0, loadMix:0, history:new Float64Array(40), head:0, last:null, grains:[] });
    let st = (points * 7 + 3) >>> 0;
    const rnd = () => { st = (st + 0x6d2b79f5) >>> 0;
      let x = Math.imul(st ^ (st >>> 15), 1 | st) >>> 0;
      x = (((x + Math.imul(x ^ (x >>> 7), 61 | x)) >>> 0) ^ x) >>> 0;
      return ((x ^ (x >>> 14)) >>> 0) / 4294967296; };
    for (let i = 0; i < Math.floor(points * 3.4); i++) {            // 306; call order matters
      const stray = rnd() < .2; let o;
      if (stray) { const sg = rnd() < .72 ? 1 : -.7; o = sg * (.07 + rnd() ** 2 * .3); }
      else o = (rnd() + rnd() + rnd() - 1.5) * .085;
      const a = rnd() * TAU, s = .55 + rnd() ** 2 * 1.3;
      const v = (.35 + rnd() * .9) * (rnd() < .85 ? 1 : -.5);
      const ph = rnd() * TAU, k = .35 + rnd() * .9;
      this.grains.push({ a, o, s, v, ph, k, faint: stray ? .55 : 1, rate: .7 + .9 * Math.abs(ph % 1), extra:false });
    }
    for (let i = 0; i < Math.floor(points * 2.4); i++) {            // 216 extra
      const o = (rnd() + rnd() + rnd() - 1.5) * .06, ph = rnd() * TAU;
      const a = rnd() * TAU, s = .4 + rnd() ** 2 * .9, v = .3 + rnd() * .8, k = .4 + rnd() * .9, rate = .7 + .9 * rnd();
      this.grains.push({ a, o, s, v, ph, k, faint: 1, rate, extra: true });
    }
  }
  push(l) { this.level = Math.max(this.level, Math.max(0, Math.min(1, l))); }
  step(now /*seconds*/) {
    const dt = Math.min(.05, this.last == null ? 1/60 : Math.max(0, now - this.last));
    if (!(dt > 0 || this.last == null)) return;
    this.last = now; this.t += dt;
    this.eased += (this.level - this.eased) * (1 - Math.exp(-dt * (this.level > this.eased ? 14 : 4.5)));
    this.level *= Math.exp(-dt * 2.6);
    this.acc += dt;
    while (this.acc > 1/60) { this.history[this.head] = this.eased; this.head = (this.head + 1) % 40; this.acc -= 1/60; }
    const blend = 1 - Math.exp(-dt * 5), m = this.mode, thinking = m === 'think' || m === 'build';
    this.thinkMix += ((thinking ? 1 : 0) - this.thinkMix) * blend;
    this.idleMix  += ((m === 'idle' ? 1 : 0) - this.idleMix) * blend;
    this.loadMix  += ((m === 'load' ? 1 : 0) - this.loadMix) * blend;
    const wj = (m === 'think' || m === 'listen' || m === 'build' || m === 'load') ? 1 : 0;
    this.joinMix += (wj - this.joinMix) * (1 - Math.exp(-dt * (wj > this.joinMix ? 3 : 2)));
    const ws = thinking ? 1.3 : (m === 'idle' || m === 'load') ? .25 : .45 + this.eased * 1.2;
    this.spinRate += (ws - this.spinRate) * blend; this.spin += dt * this.spinRate;
  }
  past(u) { const n = 40, back = Math.min(n-1, Math.max(0, Math.round(u * (n-1)))); return this.history[(this.head - 1 - back + 2*n) % n]; }
  draw(ctx, cx, cy, size, color, alpha = 1, grain = 1.45, fine = 1) {   // ctx already scaled by devicePixelRatio
    const t = this.t, T = this.thinkMix, Ld = this.loadMix;
    const breathe = 1 + .028 * Math.sin(t * .82) + .011 * Math.sin(t * 1.93 + 1.3);
    const R = size * .33 * (1 + .08 * this.eased) * breathe, px = Math.max(1, size / 170 * grain) * fine;
    const heads = [0, 1, 2].map(k => t * 2.6 + k * TAU / 3);
    const every = size < 48 && T < .01 && Ld < .01 ? 2 : 1;
    const buckets = Array.from({ length: 16 }, () => []);
    this.grains.forEach((d, i) => {
      if (d.extra && (this.joinMix < .01 || i % every)) return;
      const a = d.a + this.spin * d.v * .5, c = Math.cos(a), s = Math.sin(a);
      const L = this.past(Math.abs(Math.atan2(c, -s)) / Math.PI) * (1 - T) * (d.extra ? .45 : 1);
      let near = 0;
      if (T > .001) { for (const h of heads) { const b = (((h - a) % TAU) + TAU) % TAU;
        near = Math.max(near, b < Math.PI ? Math.exp(-b * 1.25) : Math.exp(-((TAU - b) ** 2) * 22)); } near *= T; }
      const breath = .02 * Math.sin(t * 1.3 * d.rate + d.ph) + .008 * Math.sin(t * .6 + d.ph * 2);
      const wave = .016 * Math.sin(3 * a - t * 2.2) * T;
      let gather = 1 - .6 * near + .2 * T * (1 - near), lit = 0;
      if (Ld > .001) { const hd = t * 3.6 + .7 * Math.sin(t * 2.1), len = 1.25 + .95 * Math.sin(t * 2.1 + 1.4);
        const b = (((hd - a) % TAU) + TAU) % TAU;
        if (b <= len) lit += Math.min(1, b / .1) * Math.min(1, (len - b) / .4) * Ld; }
      const on = lit / Math.max(Ld, .001);
      gather = gather * (1 - Ld) + (1.3 - 1.05 * on) * Ld;
      const r = R * (1 + d.o * gather * (1 + 2.4 * L * d.k + .5 * this.eased) + .18 * L + breath + wave);
      const sz = Math.min(px * 2.6, px * d.s * (.85 + .28 * L + .45 * near + .35 * on * Ld) * (1 + .06 * Math.sin(t * 1.1 * d.rate + d.ph)));
      let base = (.8 + .2 * L - .08 * this.idleMix) * (1 - T) + (.28 + .72 * near / Math.max(T, .001)) * T;
      base = base * (1 - Ld) + (.12 + .88 * on) * Ld;
      const shimmer = .94 + .06 * Math.sin(t * .9 * d.rate + d.ph * 3);
      const op = alpha * Math.min(1, base * shimmer * (d.faint < 1 ? .7 : 1) * (1 - Math.min(.45, Math.abs(d.o) * 1.2))) * (d.extra ? this.joinMix * .85 : 1);
      if (op <= .005) return;
      buckets[Math.max(0, Math.min(15, Math.floor(op * 15.999)))].push(cx + c * r, cy + s * r, sz / 2);
    });
    ctx.fillStyle = color;
    buckets.forEach((b, i) => { if (!b.length) return; ctx.globalAlpha = (i + 1) / 16; ctx.beginPath();
      for (let j = 0; j < b.length; j += 3) { ctx.moveTo(b[j] + b[j+2], b[j+1]); ctx.arc(b[j], b[j+1], b[j+2], 0, TAU); } ctx.fill(); });
    ctx.globalAlpha = 1;
  }
}
// Wrapper: every frame set engine.mode, call step(performance.now()/1000), then
// draw(ctx, w/2, h/2, min(w,h), ink, 1, 1.45, fine). On a mode change away from idle, reset `last`.
```

### 3.5 Composer — `Composer.swift:142-336` [V]
- **Box:** `background: var(--raised); border-radius: 28px; padding: 12px`. No border and no shadow (Studio). Clicking anywhere focuses the input.
- **Column:** gap 6. From top to bottom:
  - optional "Adding files…" line;
  - optional error line in `problem-ink` 12;
  - optional file chips: height 28, `fill` background, 12.5;
  - the **input**;
  - the **key row**.
- **Input:**
  - auto-growing textarea, 1–10 lines, 15.5px, `ink`, `padding: 8px 6px 6px`;
  - **no placeholder.** The prompt is empty; it reads "Listening" (italic) only while dictating (`:180-182`);
  - Return sends, Shift-Return or Option-Return inserts a newline, ⌘Return queues for later.
- **Key row** (`display: flex; gap: 8px; align-items: center`):
  - **`+`**: RoundKey 32, `plus` 14 medium, `fill` background (inside the composer `fill` reads about #333333). Opens the attachment menu: 168 wide, padding 6, radius 15, background `ground`, 1px `line`, shadow. Items "Photos" (`photo.on.rectangle`) and "Files" (`folder`), 14px, min height 34, icon box 18. The menu sits 8px above the key (`:75-111`).
  - Optional voice-status badge: 12.5 medium `ink-soft`, height 32.
  - Spacer.
  - **Model pill**: ComposerQuietKey. "ChatGPT" in `ink`, then 5px, "GPT-6.2 Sol" in `ink-soft`, then 5px, `chevron.down` 8.5 semibold `ink-soft`. When space is short it becomes one shortened label (`:508-548`).
  - Optional **thinking key**: RoundKey 32 with symbol `gauge.with.dots.needle.{0,33,50,67,100}percent` (`:698-723`). Only when a thinking level applies; absent in the user's screenshot.
  - **Mic**: MicKey 32, `mic`. While dictating, the icon is replaced by 5 bars.
  - **Right key** (`:304-334`):
    - composer empty and voice not available: a dead grey `arrow.up` 14 semibold in `ink-faint` on `fill`. This is the screenshot state;
    - composer empty and voice available: `key`-coloured circle with 5 voice bars (2.2 wide, 3–14 tall, 2 apart) (`:841-862`);
    - text present: `key`-coloured circle with `arrow.up` in `on-key` (white circle, dark arrow in dark mode);
    - a reply is streaming: `stop.fill`.
- **Model menu** (popover, 300 wide, padding 10; `Composer.swift:551-641`):
  - heading "Answered by" 12 medium `ink-soft`;
  - provider rows: name 14, quiet trailing word "cloud" 12, description line 12 `ink-soft`, check 11 semibold; `padding: 9px 12px`; hover radius 12;
  - the chosen provider's models are indented 14 (13.5 / 11.5, padding 6). Mock list: GPT-6.2 Sol, GPT-6.2 Astra, GPT-6.1 Terra, … (`Preview.swift:642-651`);
  - status line "Last checked 9:41 AM." and "Refresh models";
  - divider;
  - "+ Add a model…".
- **Thinking menu:** 290 wide; footnote "More thinking gives better answers to hard questions, and takes longer." (`:726-753`).

### 3.6 Preview panel — `PhonePanel`, `Emulator.swift:5207-5412` [V]
- **Container:** `width: 340; padding: 0 16px 10px; background: var(--side); border-left: 1px solid var(--line)`. Full height, column layout.
- **Header** (min height 56, gap 8):
  - left: "Preview" 15 semibold over the subtitle 12 `ink-soft` (up to 2 lines), 1 apart;
  - spacer (min 2);
  - one optional status control: a small spinner while working, or a Pill height 28 reading "Review", "Details" or "Wake";
  - **"…"**: `ellipsis` 14 semibold in **`ink`** on a 28px `fill` circle (native menu, no indicator);
  - **close**: `sidebar.right` RoundKey 28.
- **Subtitle** (`:5242-5259`):

  | State | Subtitle |
  |---|---|
  | off | "Off" |
  | missing | "Setup needed" |
  | starting | "Starting…" |
  | failed | "Couldn’t start" |
  | running, in priority order | "Not connected to this Mac" › "Waiting for your Violet" › "Updating Preview…" › "Changes on your phone" › "Sync paused" › "Screen asleep" › "Screen locked" › "From ⟨phone⟩" › **"On this Mac"** |

- **"…" menu**, in this order:
  1. "How to use Preview". Opens an alert titled "Using Preview": "Click to tap, drag to swipe, or click a text field and type. Hold Option while dragging to pinch.\n\nTry changes here on your Mac. When an app is ready, review it below the screen and choose what to send to your phone." Button: "Got it".
  2. "Sync from Phone". Only with a paired handset; disabled while working or not running.
  3. Divider.
  4. Only while running and not waiting on a handset:
     - "Enter Text" / "Hide Text Entry";
     - "Lock Screen" / "Wake Screen" (power key, 120 ms hold);
     - "Mute Sound" / "Unmute Sound";
     - "Restart Preview".
  5. "Turn Off Preview" / "Start Preview".
  6. Divider.
  7. "Developer Tools". Opens a 680-wide sheet: titled "Developer Tools", a state line ("State: …", battery %, fps) and a Done button, then cards for input/SHM, audio (host volume slider), hot-swap, OS layer (Apply initfs, Reset OS to Stock, Hard Reset, Factory Reset Disk), component studio, logs (Serial, Runtime, QEMU, Host, Agent) and the developer socket (`EmulatorControlsView.swift:303-500`).
  8. "Reset Preview" (destructive). Only in mirrored mode.
- **Between the header and the phone** (optional):
  - "Auto install on Violet" switch (when a handset is paired);
  - "Reverted to Safe OS" banner;
  - "Not connected to this Mac" banner.
  - Banners: `problem-tile`, radius 10, padding 8/10, title 11.5 medium `problem-ink`, body 11 (`EmulatorControlsView.swift:148-185`, `BuildHandOffView.swift:107-139`).
- **Phone:** fills the remaining space, `padding: 4px 0` (§3.7).
- **Quick controls row:** only when running, `padding: 8px 0` (§3.8).
- **"Review & Send" / "View Progress":** only when something is waiting to be sent. Full width, min height 38, `key` background, radius 12, 13 semibold, `paperplane` or `clock` icon, count badge (`Emulator.swift:5443-5508`).

### 3.7 Phone frame — `EmulatorScreen`, `Emulator.swift:6032-6186` [V]

```js
// G = the box the screen may use (inside the panel: width 340 − 32 = 308)
h = Math.max(13, Math.min(G.h, (G.w - 12) / 0.45 + 12));  w = (h - 12) * 0.45 + 12;  // centred
// body:   w×h, radius 0.13·w, background #0f0f0f, border 1px var(--line) (1.5px var(--key) while focused)
// screen: (w-12)×(h-12), 6px bezel on every side, radius 0.11·w, background #171717
```

- **Screen ratio:** 0.45 = 720/1600 exactly (`Emulator.width = 720, height = 1600`, `:116`).
- **Example:** a tall window caps at 308 × 670; the screen is 296 × 658 and the outer radius 40. At 760 window height the phone is about 293 × 624.
- **No device chrome.** The Mac draws no notch, no camera and no home indicator; only the body and the screen.
- **The status bar is drawn by VioletOS, not the Mac** [V]. `system/compositor/status_band.rs:1` says "Rasterize the protected status bar…". It draws the time, the Wi-Fi arcs and the battery pill. The battery number comes from host page 0x49002000, word 0 (`targets/qemu/power.rs:1-6`); the QEMU loader puts 85 there. The cream home tiles are also OS pixels. The web app only blits the framebuffer.
- **Input** (`:6066-6184`):

  | Gesture or key | Sent to the guest |
  |---|---|
  | Pointer down / move / up | normalised to 720×1600; touch states 1 (down), 2 (move), 3 (up) |
  | Option-drag | two contacts mirrored around the centre: (x, y) and (719−x, 1599−y) |
  | Pinch | two contacts at (360, 800 ± dy), dy = clamp(220·scale, 60, 680) |
  | Return | HID 0x28 |
  | Backspace / Delete | HID 0x2a |
  | Tab | HID 0x2b |
  | Escape | HID 0x29 |
  | Right / Left / Down / Up arrows | HID 0x4f / 0x50 / 0x51 / 0x52 |
  | Printable characters | sent as text; ignored when ⌘ or ⌃ is held |

  Clicking the screen gives it keyboard focus.
- **There is no volume-key capability** in `CapabilityID` (`CapabilityCatalog.swift:10-55`). It has power.key, power.wake, power.battery, input.home, input.text, input.key, input.touch/tap/swipe/multitouch, screenshot and reboot. Volume exists only as the host audio slider and the Mute menu item.

### 3.8 Home and Screenshot — `EmulatorControlsView.swift:187-301` [V]
- **Row:** two equal plain buttons, gap 2.
- **Each button:** `house` or `camera` at 16 medium (19 tall), 6px gap, label 12 medium, all in `ink-soft`. Min height 34, full width. **No background and no hover.**
- **Home:** `input.home`. On error: "Couldn’t open Home. Try restarting Preview."
- **Screenshot:** opens a popover with Pill height 30 buttons: "Copy Screenshot" (`doc.on.doc`) and "Save Screenshot" (`arrow.down.to.line`). The default file name is "Violet Preview.png". After copying, the label reads "Copied" with a `checkmark` for 1.5 s. Errors: "No screen available yet." and "Couldn’t copy the screenshot."
- **Text entry row** (from the menu): sits above, `fill` background, radius 10, padding 4/10.
  - field "Type in Preview" 13;
  - button "Enter" (empty field: sends Return) or "Insert", 12 medium;
  - `xmark.circle.fill` closes it.

### 3.9 "Hide chat" mode, the source-status block — `Sidebar.swift:613-639`, `ExternalWorkspace.swift` [V]
- **When:** only in Hide-chat mode, and only when the external coding workflow was chosen during setup (`workspace.external`, `ExternalWorkspace.swift:86-91`).
- **Layout:** a column under the panel, gap 10, `padding: 14px 20px`.
- **Status line:** 12.5 `ink-soft`, centred. Text by state:
  - "Downloading VioletOS source…";
  - "VioletOS source is ready";
  - an error: "The source folder is already in use. Move it aside to retry." / "Install Apple’s Command Line Tools to download the source." / "Couldn’t download VioletOS from GitHub. Check your connection." / "Couldn’t save VioletOS. Check free space and folder permissions." (`:13-18, 103, 112`).
- **Buttons:** a row of GlassPills, gap 8:
  - **"Quick start"** opens a popover (padding 18): "Choose an agent to copy the setup prompt.\nNo prompt? Paste in a new chat with ⌘V." (14 `ink-soft`), then three Pill-dark buttons (height 44, 112 wide) "Codex", "Claude", "Other" with hand-drawn marks. Each copies a setup prompt and tries to open the agent app. Feedback: "✓ Copied. …" (`ExternalWorkspace.swift:134-194`; `AgentDraft.swift:2-12`).
  - **"Try again"**: only after a failure.
  - **"Show source"**: only when ready. Reveals the `~/Developer/VioletOS` checkout in Finder (`:81, 117`).

### 3.10 Preview screen states and texts [V]
The screen area shows `PhoneHome.png` (720×1600 cream Home, `MAC/PhoneHome.png`, MIT-licensed repo) at 16% opacity. On top sits a box: padding 14, white .09 background, radius 18, 8px inset, forced dark scheme, 14px gap (`Emulator.swift:6117-6217`).

| State | Content |
|---|---|
| off (default) | "Try apps here before sending them to your phone." (12.5, white .7) + Pill raised 32 **"Start Preview"** |
| starting | white `load` ring 64 + "Starting VioletOS" (13, white .7) |
| failed(why) | why (12, white .6, up to 5 lines) + "Try Again" |
| missing, with a checkout | "This checkout has no emulator built. Build it once (a few minutes), or choose a VioletOS folder that has one." + "Build the emulator" / "Choose a folder" |
| missing, no checkout | "The optional local emulator needs a VioletOS source folder with the emulator built. Choose that folder, or pair a VioletOS phone." + "Choose a folder" |
| a build is being installed | `build` ring 56 + "Building the app" (14 `ink`) on `ground` |
| waiting on a handset | `iphone` 30 + "Waiting for your Violet" / "Choose your Violet" (17 medium white) + explanation + "Sync from Phone" / "Review phone changes" (`:5960-6029`) |
| running | the live framebuffer |

### 3.11 Chat thread (if kept) [V]
- **Column:** max width 700, `padding-top: 60`, items 22 apart (`AgentView.swift:280-326`). The top edge fades out over 5% (`:1658-1664`).
- **Your message:** right-aligned, 15px with +3 line spacing, `padding: 10px 15px`, radius 22, `fill` background, at least 120 from the left (`:860-875`).
- **Agent reply:** plain text, 15.5 with +5 line spacing (`:994-1001`). The live reply carries a 28px ring mark; older replies show a static `circle.dotted` (`Ring.swift:170-191`).
- **Composer:** fixed at the bottom with `padding-bottom: 18`.

---

## 4. Icons (all SF Symbols; the asset catalogue contains only the AppIcon) [V]
The AppIcon (`Assets.xcassets/AppIcon.appiconset/agent-*.png`) is the ring drawn in black dust on a grey gradient tile; it is generated by `RingIcon`, `Ring.swift:285-315`.

| Control | SF Symbol | lucide-react |
|---|---|---|
| Sidebar toggle | `sidebar.left` | `PanelLeft` |
| Hide Preview | `sidebar.right` | `PanelRight` |
| New chat | `square.and.pencil` | `SquarePen` |
| Missions | `flag` | `Flag` |
| Apps | `square.grid.2x2` | `LayoutGrid` |
| Games | `gamecontroller` | `Gamepad2` |
| Violet, phone key, banner | `iphone` | `Smartphone` |
| Shop | `bag` | `ShoppingBag` |
| Settings | `gearshape` | `Settings` |
| Hide/Show chat | `bubble.left` | `MessageCircle` |
| Banner close | `xmark` | `X` |
| Attach | `plus` | `Plus` |
| Model chevron | `chevron.down` | `ChevronDown` |
| Mic / muted | `mic` / `mic.slash` | `Mic` / `MicOff` |
| Send / stop | `arrow.up` / `stop.fill` | `ArrowUp` / `Square` (filled) |
| Chips | `hammer`, `cpu`, `shield` | `Hammer`, `Cpu`, `Shield` |
| Thinking | `gauge.with.dots.needle.*` | `Gauge` |
| Preview options | `ellipsis` | `Ellipsis` |
| Home / Screenshot | `house` / `camera` | `House` / `Camera` |
| Copied / copy / save | `checkmark` / `doc.on.doc` / `arrow.down.to.line` | `Check` / `Copy` / `ArrowDownToLine` |
| Close text entry | `xmark.circle.fill` | `CircleX` |
| Attach menu | `photo.on.rectangle`, `folder`, `paperclip` | `Images`, `Folder`, `Paperclip` |
| Warnings | `exclamationmark.triangle.fill` | `TriangleAlert` |
| Static reply mark | `circle.dotted` | `CircleDashed` |
| Review & Send | `paperplane` / `clock` | `Send` / `Clock` |
| Appearance | `sun.max` / `moon` / `circle.lefthalf.filled` | `Sun` / `Moon` / `Contrast` |
| Shop header | `arrow.clockwise`, `arrow.up.right` | `RotateCw`, `ArrowUpRight` |
| Build glyphs | `checkmark`, `pause`, `chevron.right` | `Check`, `Pause`, `ChevronRight` |

Built-in app symbols used on the Apps page (`BuilderView.swift:1087-1094`):

| App | SF Symbol |
|---|---|
| Music | `music.note` |
| Recorder | `waveform` |
| Compass | `location.north.circle` |
| Calculator | `plus.forwardslash.minus` |
| Notes | `note.text` |
| Maps | `map` |
| Health | `heart` |
| Chess | `checkerboard.rectangle` |
| Arcade | `gamecontroller` |
| Browser | `globe` |
| Pixels | `square.grid.3x3` |
| Store | `bag` |
| Missions | `flag` |
| Settings | `gearshape` |

---

## 5. Other pages, for faithful stubs [V]
All pages use a centred column of max 700 with padding `55px (18+32) 89px`, a display-34 title and a `ground` background unless noted.

| Page | What it shows |
|---|---|
| **Missions** (`Missions.swift:190-369`) | Title "Missions" (top padding 40).<br>Leaderboard card: "Leaderboard" 20 semibold, rows with a 48px avatar circle, name 16 medium, "N contributions", points in display 34 or 28.<br>Source line "Bundled missions / Saved missions / Checking GitHub…" with a refresh icon.<br>Filters "All · Apps · OS · Security": height 28, padding-x 13, the chosen one on `chosen-tile`, the others plain words in `ink-soft`; "N pt to earn" on the right.<br>Grid: columns 270–480 wide, gap 20.<br>Card: padding 22, radius 16, `raised` (hover `fill`); 145-tall artwork, name display 22, summary 13.5 `ink-soft`, points display 27 + "points", **Build** Pill dark 34.<br>Expanded: "The problem" (problem tile), "What to build", "Build in Preview" / "Start mission", "View issue". |
| **Apps** (`BuilderView.swift:334-489`) | Title "Apps" + segmented "All apps \| Your apps" (210 wide).<br>All apps: Featured card (233 tall, `raised`, radius 24, "Featured" caption 12 medium) and "From everyone" poster grid (adaptive min 152, gap 8, posters at ratio 1/1.618, radius 13, title 14 medium, subtitle 12).<br>Your apps: "Your apps" heading + "See all N" + **"+ New app"** Pill 30. Empty state: "Nothing yet. Ask your agent for an app, or take on a mission and earn points for it." + "See the missions".<br>App detail opens as a modal box over a black 34% scrim. |
| **Games** (`GamesPage.swift:28-88`) | Title "Games", Featured card, "All games" (15 medium), poster grid with Get / Play / "Play on Mac" actions.<br>Loading: "Checking game releases…".<br>Detail box over a black 55% scrim. |
| **Shop** (`BuyVioletView.swift:8-178`) | Header (top padding 52, bottom 1px `line`): "Shop Violet" 14 medium + subtitle 11.5 ("Secure checkout via TellViolet and Stripe" / "Loading secure checkout…" / "Order confirmed"), then Pills "Restart", reload icon, "Open in browser ↗".<br>Body: web view of https://tellviolet.com/ (`BuyViolet.swift:37`). Loading: `load` ring 34 + "Loading TellViolet checkout…". Error: "Couldn’t load checkout" + "Try again" / "Open in browser".<br>The Preview panel is hidden here. [I] On the web, use an iframe or a plain link if the site refuses framing. |
| **Settings** (`Sidebar.swift:1566-1671`, `LookBuilder.swift:17-58`) | Inner list 148 wide (`side` background, right hairline, top padding 72): heading "Settings" 12 medium, items "Look", "Models", "Updates" (SidebarRow style).<br>Look: display 34 "Look", a live preview stage and choices: "Ground color", "Appearance", "Talk key", "The ring".<br>Models: "ChatGPT account", "GitHub account", "On this Mac" (local models).<br>Updates.<br>The Preview panel is hidden. |
| **Violet tab** (sidebar "Violet"; `Sidebar.swift:755-843`) | Unpaired: segmented "Show QR code \| Use Mac camera", "Scan this with your Violet" (display 34), a 236px white QR tile (radius 28), instructions, and "No phone? Start the emulator".<br>Paired: a 290×620 phone + name (display 34), a status dot with "Connected" / "Offline", "Start the emulator" / "Turn the emulator off" Pill 34, sections "On it", "Connection", "Shield". |