# Accessibility

What the app does for people who use a screen reader, the keyboard or strong
contrast, how that is checked, and what nobody has checked yet.

## What the app does

- **Colors.** Text has a contrast of at least 4.5:1 against what is behind it
  (3:1 for large text), in light and dark, with each of the five accent colors
  and in high contrast. That includes placeholders, messages on a tinted box and
  the colors of code. `--c-danger`, `--c-success`, `--c-warning` and
  `--c-accent` are for dots, borders and buttons; the same colors as words are
  `--c-danger-text` and so on, which `text-danger` uses by itself.
- **Keyboard.** Everything on a screen is reached with Tab, in the order of the
  document, and shows where the keyboard is. A modal window takes the keyboard,
  keeps it until it closes and gives it back (`src/lib/modalFocus.ts`). It
  focuses the window and not its first button, so a key that was meant for the
  chat cannot answer an approval.
- **Names.** Every field and every button has a name that a screen reader says.
- **Messages.** A status message is announced also when it appears together with
  its box (`src/lib/statusAnnouncer.ts`).
- **Settings → Appearance** has high contrast, a stronger focus ring, larger
  text and reduced motion.

## How it is checked

All of this runs for every pull request, in the `frontend` job. A release needs
that job to have passed for the exact commit it is built from.

| Check | Command | What it looks at |
| --- | --- | --- |
| Rules over the document | `pnpm a11y` | Names, roles, ids and lists of the built page and of rendered parts; every field in the source has a name; every color definition is readable |
| Audit in a real browser | `pnpm build && pnpm a11y:browser` | Every screen of the built app: the first setup, a chat with an answer in it, Studio, each tab of the settings and each entry of the app menu |

The browser audit measures the contrast of each text in twelve looks, asks the
browser for the names it gives to a screen reader, compares the order on the
screen with the order in the document, presses Tab through the whole screen, and
watches messages arrive. It uses the Chrome or Chromium of the machine and
downloads none. `AUDIT_ONLY="Settings › Peers" pnpm a11y:browser` looks at one
screen.

Each rule has an example that breaks it and the same example repaired, and the
test expects exactly that rule for the first and nothing for the second.

## What is not checked

- **It is not a WCAG conformance claim.** Most of WCAG needs a person: whether a
  name says the right thing, whether an error helps, whether a page makes sense
  when it is read aloud.
- **No screen reader takes part.** VoiceOver, NVDA and Orca differ from what a
  browser reports, and the app runs in WebKit on macOS and Linux while the audit
  uses Chromium.
- **Screens are looked at without data.** The native core is not there, so apart
  from the chat a panel shows its empty state or its error. What appears after
  more clicks, such as an approval, is covered by the rules over the source and
  not by the browser.
- **Text on a picture or a gradient** is counted and not decided.
- Zoom, high-contrast modes of the operating system, borders and icons (3:1),
  the size of buttons, and the pages for a paired phone.
