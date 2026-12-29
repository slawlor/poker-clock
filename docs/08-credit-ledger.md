# Host credit ledger

An optional player bank for hosts who hold deposits or extend credit. **Off by default.**

- [What the balance means](#what-the-balance-means)
- [Turn the module on or off](#turn-the-module-on-or-off)
- [Open the ledger](#open-the-ledger)
- [Set your credit policy](#set-your-credit-policy)
- [Record transactions](#record-transactions)
- [Debt ageing and overdue debts](#debt-ageing-and-overdue-debts)
- [Interest](#interest)
- [Statements and payment notices](#statements-and-payment-notices)
- [Recording transactions safely](#recording-transactions-safely)
- [Import an existing statement](#import-an-existing-statement)
- [Credit in the tournament control room](#credit-in-the-tournament-control-room)
- [Exports, imports and backups](#exports-imports-and-backups)
- [Privacy](#privacy)

## What the balance means

Each player has one signed balance equal to the sum of their immutable ledger entries:

| Balance | Meaning |
| --- | --- |
| Positive (`$50.00`) | Money you hold **on deposit** for the player |
| Zero | **Square** |
| Negative (`-$50.00`) | Player **owes you** $50.00 |

> **Warning:** Credit entries are bookkeeping only. They never change tournament prize/bounty pools and never register or buy a player into a game.

## Turn the module on or off

Enable and restart the server:

```sh
poker-clock serve --credit
# or: CREDIT_ENABLED=1 poker-clock serve
```

Or in `config.toml`:

```toml
[modules]
credit = true
```

In Docker, pass `-e CREDIT_ENABLED=1`. Disable with `--no-credit` or by removing the setting and restarting.

When off: credit routes return `404`, UI surfaces disappear, exports omit credit, and fresh databases omit credit tables. Existing data is preserved intact and returns when re-enabled.

## Open the ledger

Go to **Admin → Credit** (`/admin/credit`). The **Accounts** table shows every player's balance, status, debt age, overdue badge, and credit limit/headroom, with totals at the top. Click **Open** on a player to record entries, adjust their limit, or download statements.

> **Warning:** Set an admin PIN if anyone else shares your network. See [Configuration](03-configuration.md).

## Set your credit policy

Configure global rules in the **Credit policy** card and click **Save policy**:

| Setting | Default | Purpose |
| --- | --- | --- |
| Host name | `Host` | Shown on statements (max 200 chars, no newlines, cannot contain `"owed to"` or `"owes you"`). |
| Currency symbol | `$` | 1–8 letters or currency symbols (`$`, `€`, `£`, `kr`, `CHF`; no digits, spaces, or signs). |
| Transactions on a statement | `17` | Recent rows listed (`1–200`); older entries collapse into Prior Balance. |
| Grace period (days) | `21` | Unpaid days before debt flags **overdue** and accrues interest (`0` = immediate). |
| Interest (% per year) | `0` (off) | Annual simple interest rate on unpaid principal past grace. |
| Same-night reminder | On | Prompts after borrows and adds a reminder line on statements with debt. |
| Default credit limit | None | Host-wide max debt; overridden by per-player limits. |
| Over-limit borrows | Warn | `Warn` asks for confirmation; `Block` refuses (applies to borrows and negative adjustments). |
| Payment instructions | `Please arrange payment with {host}.` | Shown on statements when money is owed. Supports `{host}`, `{player}`, `{amount}`. Cannot contain `CURRENT BALANCE:` or `Prior Balance` lines. |

Open any player to set an individual **Credit limit** (blank uses the host default) and click **Save account settings**.

## Record transactions

Open a player, pick a type, enter an amount (plain number like `100.50`, no `$` or commas), optional note (max 500 chars), and optional backdate, then click **Record**:

| Type | Statement label | Effect |
| --- | --- | --- |
| Deposit | Deposited | Increases balance. |
| Withdraw from deposit | Withdrew | Decreases balance; cannot exceed deposit as of that date (record excess as a borrow). |
| Borrow | Borrowed | Decreases balance; spends deposit first, remainder becomes debt. |
| Paid back | Paid Back | Increases balance. |
| Adjustment (signed) | Adjustment | Increases or decreases by the signed amount. Negative adjustments follow credit-limit rules. |
| Interest | Interest | Decreases balance; created only by **Post accrued interest**. |

### The ledger is immutable — void, don't delete

Entries are never edited or deleted. To undo one, click **Void** in **History** and confirm. Voiding appends an offsetting adjustment dated now while keeping the original visible.

- A transaction can be voided once, and a void cannot itself be voided (record a fresh transaction or re-post interest instead).
- If a void pushes debt past the credit limit, confirm the projected balance first (allowed even in block mode for genuine error correction).
- Voiding either side of a settle-up credit transfer reverses both sides together; check **Paid outside the ledger** only if they actually settled outside the ledger.

> **Warning:** Voids are dated when recorded, so send a fresh statement after correcting an entry a player has already seen.

### Dates: backdating and future dates

- Future dates are rejected (5-minute clock skew allowed).
- Backdating is allowed; ageing and interest calculate from the entry's date. Backdated withdrawals/debits cannot leave a later withdrawal unfunded or exceed deposit as of that date.
- Backdating before the last interest posting asks for confirmation; the backdated lot still accrues from its own grace expiry.

Entries recorded from the tournament control room link to that tournament for reference only.

## Debt ageing and overdue debts

Unpaid principal is tracked FIFO (oldest first):

- Inflows pay posted interest first, then the oldest unpaid principal, then become deposit.
- Outflows spend deposit first; any excess becomes a new principal lot dated at that entry.

**Debt age** shows whole days since the oldest unpaid lot; accounts flag **overdue** once age exceeds the grace period.

## Interest

When an annual rate is set:

- **Simple interest** accrues per whole day past the grace period on unpaid principal only (never on interest).
- Never posted automatically: open a player to preview **accrued interest** and click **Post accrued interest** to record it.
- Each posting records a covered-through timestamp so the same days are never charged twice. Voiding an interest posting makes those days chargeable again.

> **Warning:** Agree on the rate and grace period with players before posting interest, and verify the preview amount before confirming.

## Statements and payment notices

On a player's card: **Statement .txt** downloads `<Player Name>.txt`, **Copy statement** copies to clipboard (with manual selection fallback), and **Email statement** opens a prefilled mailto draft when an email is on file. On the Accounts card, **Download all statements (.txt)** combines all accounts with activity.

Transactions list newest first with running balances and a **Prior Balance** row, rendered in your browser's time zone (`time_zone` or `tz_offset_minutes` query parameter for API callers):

```text
CURRENT BALANCE: $   120.00 owed to Host


Recent Transactions:

DATE/TIME               DESCRIPTION         WITHDRAWLS      DEPOSITS               BALANCE
---------------------   ---------------    -----------   -----------        --------------
2026-12-18 09:41 PM     Borrowed           -$   120.00                        -$    120.00
                        Prior Balance                                          $      0.00

Please arrange payment with Host.
Please repay borrowed funds the same night at cash-out when you can.
```

*(Keep `WITHDRAWLS` spelled as shown — statement import matches this exact format.)*

## Recording transactions safely

Enter plain decimal amounts (`1000.25`) without symbols or commas. The browser attaches an `operation_id` so retrying after a lost response does not double-post (reload the page first if unsure). API clients may supply a unique `operation_id` (1–128 chars: letters, digits, `-`, `_`) on credit and cash entry creation; resending with the same fields returns the existing record, while reusing the ID for a different payload returns HTTP 409.

## Import an existing statement

To migrate balances or history from another app, use [credit migration](10-data-and-backups.md#credit-migration) instead.

To seed an **empty** account from a statement `.txt` in the format above:

1. Open a player with zero transactions.
2. Choose the `.txt` file under **Import an existing statement** and click **Import statement**.

The import is all-or-nothing: transactions must be newest-first, valid (no future dates > 5 min), and every running balance, prior balance, and current balance must agree (a nonzero prior balance becomes an opening adjustment; use ISO timestamps with offsets for ambiguous DST hours). Imported interest rows mark interest covered through their date.

> **Warning:** Statement import is one-way — once transactions exist, another statement cannot be imported into that account. Double-check the file and player first.

## Credit in the tournament control room

When enabled, the control room adds a **Host credit** card for entered players with **Borrow**, **Paid back**, and **Withdraw** buttons linked to the tournament. Policy warnings/blocks apply normally, balances stay admin-only, and pools are untouched.

## Exports, imports and backups

- **All data** and **Players** JSON exports include credit settings, limits, and transactions when enabled (deduped on re-import). Importing policy or limit changes requires explicitly ticking **Replace local credit policy** in the preview.
- Importing a file with credit data while the module is off skips the ledger with a note and imports everything else.
- `poker-clock backup` always includes the credit tables in SQLite.

> **Warning:** Exports, backups, and statements contain private financial balances. Store and share them carefully.

## Privacy

Credit data never appears on public pages or APIs. Set an admin PIN on shared networks, and keep admin traffic on HTTPS (see [Mobile & PWA](09-mobile-and-pwa.md)).

---
[← Manual home](README.md) · [Previous: Players and seasons](07-players-and-seasons.md) · [Next: Mobile and PWA](09-mobile-and-pwa.md)
