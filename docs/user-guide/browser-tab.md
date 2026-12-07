# Browser tab

The Browser tab shows a page from an installed Chrome, Edge or Chromium inside TUICommander. The browser runs headless and its screen is streamed into the tab, so the page you see is the page your agents drive.

- **Open** it with the tab menu or the `open-browser` action. Type an address in the toolbar; back, forward and reload work as in any browser.
- **From the command palette**: type an address with or without its scheme (`github.com`, `localhost:5173`, `https://example.com/a`). The first entry, **Open … in a Browser tab**, opens it on Enter. Words and commands get no such entry. Desktop only.
- **Not itself**: TUICommander's own interface does not open in a Browser tab. That page would resize your terminals; a notice explains the refusal.
- **Input**: mouse, wheel, keyboard, IME and copy/paste reach the page. Native `<select>` lists, JavaScript dialogs, file pickers and downloads are drawn or handled by TUICommander. A download is saved in your Downloads folder and a toast reports it. Links that open a new window become new Browser tabs.
- **Page menu**: right-click the page to copy its URL or open it in your external browser. In a split layout, right-click the terminal to open the terminal menu instead.
- **Agents** use the `browser` tool on the same page: they read a compact text snapshot, click and fill by reference, and get a summary of what each action changed. While an agent acts, the tab shows a pill, a highlight on the target and a ghost pointer.
- **Agent control** (toolbar): agents may inspect and navigate localhost pages without asking. Running JavaScript (`eval`) and visiting other hosts need you to switch Agent control on for the tab. The choice is yours alone: agents cannot grant it. It is forgotten when the tab closes.
- **Typing wins**: while you type in the tab, agent keyboard actions wait (`browser_user_typing`).
- **Secrets**: an agent can fill a password from the secrets you stored without ever seeing it.
- **Uploads** by agents are limited to files inside the repository.

The browser stops when the last tab closes and when TUICommander quits.

**Sign-in:** The integrated browser disables WebAuthn because it cannot show the native passkey dialog. Use another sign-in method if the site offers one, or open the site in your regular browser if it requires a passkey or security key. This does not change your regular browser settings or saved passkeys.
