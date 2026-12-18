---
name: OSSI Optimizer
description: Dark desktop interface with a persistent dial, glass sheet and inline change details.
colors:
  bg: "#08080a"
  text: "#f5f5f6"
  dim: "rgba(255, 255, 255, 0.68)"
  faint: "rgba(255, 255, 255, 0.6)"
  line: "rgba(255, 255, 255, 0.07)"
  fill: "rgba(255, 255, 255, 0.07)"
  fill-strong: "rgba(255, 255, 255, 0.14)"
  ember: "#ff6a2b"
  on-ember: "#1d0b03"
  red: "#ff3d55"
  red-text: "#ff8c9a"
  ok: "#42d98a"
  hot: "#ffffff"
  wait: "rgba(255, 255, 255, 0.5)"
  off: "rgba(255, 255, 255, 0.13)"
  cta-top: "#ff9253"
  cta-bottom: "#f2551b"
  segment-selected: "rgba(255, 255, 255, 0.15)"
  field: "rgba(0, 0, 0, 0.22)"
typography:
  body:
    fontFamily: "Inter Variable, Segoe UI Variable Text, Segoe UI, system-ui, sans-serif"
    fontSize: "13px"
    fontWeight: 400
    lineHeight: 1.4
    letterSpacing: "-0.005em"
  dial:
    fontFamily: "Inter Tight Variable, Inter Variable, Segoe UI Variable Display, sans-serif"
    fontSize: "calc(var(--d) * 0.38)"
    fontWeight: 300
    lineHeight: 1
    letterSpacing: "-0.055em"
  sheet-title:
    fontSize: "18px"
    fontWeight: 600
    lineHeight: 1.25
    letterSpacing: "-0.02em"
  row-title:
    fontSize: "14px"
    fontWeight: 550
    letterSpacing: "-0.012em"
  group:
    fontSize: "12px"
    fontWeight: 500
  mono:
    fontFamily: "JetBrains Mono, Cascadia Mono, Consolas, monospace"
    fontSize: "12px"
    fontWeight: 500
  cta:
    fontSize: "15px"
    fontWeight: 600
    letterSpacing: "-0.01em"
rounded:
  sheet: "28px"
  row: "16px"
  pill: "999px"
  field: "14px"
  toast: "23px"
spacing:
  sh: "24px 28px 12px"
  list: "0 12px 28px"
  row: "11px 16px"
  grp: "14px 16px 5px"
  facts: "4px 16px"
components:
  sheet:
    rounded: "{rounded.sheet}"
  row:
    rounded: "{rounded.row}"
    padding: "{spacing.row}"
  cta:
    textColor: "{colors.on-ember}"
    typography: "{typography.cta}"
    height: "50px"
    padding: "0 24px 0 28px"
    rounded: "{rounded.pill}"
  btn:
    height: "36px"
    padding: "0 18px"
    rounded: "{rounded.pill}"
  switch:
    width: "42px"
    height: "26px"
    rounded: "{rounded.pill}"
  segment-checked:
    backgroundColor: "{colors.segment-selected}"
    textColor: "{colors.text}"
    height: "34px"
    padding: "0 24px"
    rounded: "{rounded.pill}"
  field:
    height: "52px"
    backgroundColor: "{colors.field}"
    rounded: "{rounded.field}"
  dialog:
    rounded: "{rounded.sheet}"
    padding: "28px 28px 24px"
  toast:
    rounded: "{rounded.toast}"
    padding: "8px 8px 8px 18px"
---

# Design System: OSSI Optimizer

## Overview

**Creative North Star: "OSSI Optimizer"**

The approved [Glass + Dial reference](design/reference.html) and [plan 07b `10](plan/07b-nyt-design.md) define a dark window with a round instrument and a single reading surface. The dial moves left when a sheet opens. Scan, measurement and empty history can occupy the center. Sign-in and Settings hide the dial.

[App](src/app/App.tsx) keeps the instrument mounted. [Dial state](src/app/dial.ts) maps each screen to its position, tone, segments, center text and accessible label. The frontmatter records the current [theme tokens](src/shared/theme/tokens.css), [base rules](src/shared/theme/base.css) and [app CSS](src/app/app.css). [Decisions](DECISIONS.md) documents the compact layout adopted after the reference.

**Key Characteristics:**
- A dark background, warm radial light and translucent controls.
- One thin, tabular count surrounded by ticks and state segments.
- Grouped rows with explanatory text, inline disclosure and trailing controls.

## Colors

### Primary

**Ember** marks the plan and next action. The main button blends cta-top into cta-bottom vertically and uses on-ember text. A selected plan item is ember unless it carries an irreversible or security cost, when its segment becomes red.

### Secondary

- **Hot white** means a write is in progress. **OK green** means read-back succeeded. **Wait** marks in-progress or restart/sign-out pending states. **Off** marks inactive segments.
- **Red** marks problems and blocked states. **Red text** is the lighter variant used for costs, unsuccessful status and negative comparisons. A failed toast uses ember for its icon, an exception to the problem colors.
- In [Report](src/screens/report/Report.tsx), segments reflect what is currently in place. Undone and superseded items are dim. The report's verified history and current state can differ.

### Neutral

Text sits above dim descriptions and faint group labels on bg. The reference gives dim and faint white at 58% and 36%. Runtime raises them to 68% and 60%. Line and fill share a value but serve separate roles. Fill-strong marks selected navigation and small control hover.

## Typography

**Body and headings** use Inter Variable. **Display** uses Inter Tight Variable. **Technical text** uses JetBrains Mono. [Bundled fonts](src/shared/theme/fonts.css) supply both Inter families at 100–900 and mono at 500. The number utility and dial counts use tabular figures.

### Hierarchy

- **Display.** The reference uses 150px and 110px counts. Runtime scales the count with dial diameter `--d`. Long values use `calc(var(--d) * 0.15)`, weight 400 and −.035em tracking. The action or message title uses 25px/1.2, 600, −.025em. Units are 15px and metadata 13px.
- **Headings.** A sheet title is an h1 in the app, an h2 in the reference. Dialog h2 uses 20px/1.25, 600 and −.02em tracking. Sheet group labels use the group role.
- **Rows.** The row-title role sits over a 12.5px dim description. Tags are 12px. Subrows use 13px at 450. Technical details allow text selection and wrap anywhere.

## Layout

[Window configuration](src-tauri/tauri.conf.json) starts at 1120 × 720 with a 900 × 600 minimum. `.win` is a size container. The 60px bar sits above a stage with absolutely positioned dial, under-dial content and sheet. Scrolling belongs to the list or dialog body.

- **Center.** The dial center is at 50cqw / 45.8cqh with diameter `min(62.8cqh, 520px)`. At heights up to 659px the basic stage uses 42cqh and `min(54cqh, 460px)`. Alert and side have their own rules.
- **Wide side layout.** The sheet starts at `--sx: max(42.7cqw, calc(100cqw - 882px))` and caps at 860px. Top, right and bottom offsets are 68px, 22px and 22px. The dial centers horizontally in the remaining left column with diameter `min(55cqh, calc(var(--sx) - 82px), 520px)`.
- **Compact side layout.** Width up to 1279px **or** height up to 779px activates `--sx: clamp(312px, 32cqw, 360px)` and `--d: min(42cqh, calc(var(--sx) - 72px), 280px)`. This includes the default window. The under-dial gap becomes 16px. Hardware text hides and closed interactive plan rows truncate their description to one line.
- **Narrow and low.** Up to 999px wide, sheet header padding becomes 20px 24px 10px, tags move to a third line and detail labels shrink from 104px to 84px. Up to 659px high, header padding becomes 16px 24px 10px.
- **Public site.** [Landing CSS](landing/style.css) imports the same fonts and tokens but uses `#060606`, a centered `min(88%, 1232px)` wrapper and 16px/1.55 body at 450. Its main title uses `clamp(76px, 7.7vw, 126px)` at 550 with 1.04 line height and −.033em tracking before responsive overrides.

## Elevation & Depth

`.glass` layers a white gradient from 8.5% to 3.8% over `blur(36px) saturate(160%)`. `.btn.glass` removes backdrop filtering. Menus and dialogs use solid glass from `rgba(46,43,44,.94)` to `rgba(27,26,28,.95)`. The modal scrim uses `rgba(4,4,6,.5)` with 14px blur.

**Shadow Vocabulary**

- Glass uses `inset 0 1px 0 rgba(255,255,255,.17), inset 0 0 0 1px rgba(255,255,255,.055), 0 24px 60px -24px rgba(0,0,0,.7)`.
- The primary glow is `0 12px 36px -8px rgba(255,98,36,.65)` with separate inset highlights and rim. Disabled CTA removes the shadow.
- Controls respond in 140ms. Dialog and toast entrances use 220ms. Sheet and dial movement use 420ms with `cubic-bezier(.16,1,.3,1)`. Layout shifts animate while resizing follows immediately. Active measurements without an issue set `data-still`. Reduced motion disables animation and transitions, differing from the planned crossfade.

## Shapes

Sheet and dialog share the sheet radius. Rows and alerts use the row radius. Navigation, segments, switches and actions share the pill radius. Exceptions include 14px form fields, 23px toasts and 7px skeletons. Dial, status dots and avatars are circular.

## Components

[Shared parts](src/shared/ui/parts.tsx) implement Under, Sheet, Group, Dot, Facts, Switch, Segmented, Loading and ErrorFlag. [Plans](src/screens/plans/Plans.tsx) shows their composition.

- **TitleBar and Avatar.** The [navigation](src/shared/ui/TitleBar.tsx) extends the reference's Optimize, History and This PC with Startup, Cleanup, Restore and Settings. Its glass capsule has 4px padding and a 2px gap. Buttons are 30px high with `clamp(8px, 5cqw - 46px, 17px)` inline padding. Hover brightens text. Current adds fill-strong and an inset highlight. Disabled current uses fill without shadow. [Avatar](src/shared/ui/Avatar.tsx) uses 20px, 40px or 84px circles, falling back from an unavailable account image to initials. Guest and waiting states use a mark or spinner.
- **Dial and Under.** [Dial](src/shared/ui/Dial.tsx) draws a 420-square SVG with 120 default ticks and a separate glow pass. Measurement uses 60 ticks. On the start screen its center is a button. Hover brightens the ring to 1.18, press to .92 and focus moves the outline offset to 5px. Under aligns choice, facts and next action centrally. Facts omits an empty list. It uses 5px markers and 12.5px text, reduced to 12px with 3px 14px gaps in compact mode.
- **Sheet and Group.** A sheet can signal busy state. Its header leaves room for an aside. The scrolling list fades over its final 28px. Group pairs an h2 with an optional tabular note and 10px gap. Rows use `7px minmax(0, 1fr) auto auto` with 2px 14px gaps for dot, copy, tag and action. The 1px divider starts 37px in. Interactive hover adds 5% white. Open rows use 6%, an inset highlight and 14px/18px top/bottom padding. Details expand in place.
- **Actions.** CTA hover brightens to 1.12, glass button hover to 1.5. Both press to .985 scale and .9 brightness, with .38 disabled opacity. CTA also reduces saturation. Small CTA is 40px high. Compact `.under .acts` reduces CTA and large secondary to 44px. The direct plan CTA remains 50px. Ghost and mini use 30px and 28px heights, 0 13px padding and .45 disabled opacity. Keyboard focus defaults to a 2px white outline at .92 alpha offset 3px.
- **Switch and Segmented.** The switch has a 20px thumb inset 3px. Checked translates it 16px over a `#ff8444` to `#ee551d` gradient. Disabled reduces opacity and saturation. The radio group uses 4px padding and 2px gaps. Arrow keys wrap selection. Narrow buttons use 0 20px padding. Small row segments use 28px height and 0 14px padding.
- **Sign-in.** [Fields](src/screens/account/SignIn.tsx) embed an 11px/500 label above 14.5px/500 input text with 22px 16px 7px padding. Hover raises the inset border to 16% white. Focus uses a 1.5px inset at 60%. At heights up to 680px standard fields shrink to 48px. Code fields use separate mono sizing.
- **Feedback.** Loading waits 250ms before showing three 14px skeleton lines. ErrorFlag uses an alert, selectable technical text and an optional action. [Overlay](src/shared/ui/Overlay.tsx) traps focus and returns it on dismissal. Dialog widths cap at 480px or 540px wide. Status toasts sit 24px above the bottom and have a 46px minimum height.

## Do's and Don'ts

### Do:

- **Do** bind the dial count, segment colors and row state to the same current plan or report.
- **Do** follow “Brug engelsk i hele appen, også i login, indstillinger, fejl og ændringsnoter.” [App strings](src/shared/i18n/en.ts) and the [landing page](landing/index.html) use English. No mixed Danish and English copy was found in the sampled UI.

### Don't:

- **Don't** mark a change green until read-back confirms it. Missing measurements display “—”.
- **Don't** use the reference's sample counts as data or carry its fixed dial type sizes into the responsive stage.
