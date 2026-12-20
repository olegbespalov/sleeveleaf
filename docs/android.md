# Sleeveleaf on Android

[Back to the README](../README.md) · [Desktop collection guide](collection.md)

Your computer holds the main collection. Download it once to browse and
edit cards offline. Use **Sync now** to exchange changes with your computer.
The [scanner](#scan-a-stack-from-one-set) uses the same pairing and sends
its own draft separately.

[Pair a phone](#pair-your-phone) · [Edit cards](#add-a-card-or-change-a-quantity) · [Sync changes](#sync-changes-with-your-computer) · [Scan a stack](#scan-a-stack-from-one-set) · [Troubleshoot a connection](#if-the-phone-cannot-find-the-computer)

## Install or update

Download the file ending in `-android.apk` from
[GitHub Releases](https://github.com/olegbespalov/sleeveleaf/releases)
and open it on your phone. Install updates over the existing app to keep
your data. You can also [build a debug APK](development.md#android-setup).

**Switching from a debug build?** Sync pending edits and send any scanner
drafts before uninstalling it. The release uses a different signing key,
so Android requires you to uninstall the debug build first. This clears
local data and you'll need to pair again.

## Pair your phone

Connect both devices to the same private network. Keep Sleeveleaf open on
the computer throughout pairing and the first download.

1. **Computer** — Open **Settings → Android collection sharing**. Select
   the local address for that network, turn on **Share collection**, then
   click **Pair a phone**.
2. **Phone** — Tap **Scan collection QR code** and point the camera at the
   code on your computer. You can also use **Enter pairing details**.
   If you skipped setup, start from **Collection → Connect to computer**.
3. **Computer** — Check the phone name and click **Allow access**.
4. **Phone** — In **Collection**, tap **Download collection**. If you're
   still on the **Sync** screen, tap **Sync now**.

If the code expires, click **Pair a phone** to get a new one.

After restarting the desktop app, turn **Share collection** back on to sync.
Your phone stays paired.

## Find a card offline

Search **Collection** by name, collector number, or storage location.
For a shortcut across cards, sets, decks, and sections, tap the magnifying
glass. **Quick search** handles minor typos and set codes with numbers
such as `GRD 7a`. From a card, press Back once for the results and again
to return to the gallery with your filters intact.

- Tap the foil count to show Foil and Etched copies. In **Summary**, tap a
  type, rarity, color, or language to filter. Tap again to clear it. Totals
  still cover the whole collection, album, or deck.
- Open **Filters** to choose a universe, set, faction, release year, or
  artist. In **Card properties**, combine a phrase in **English Oracle text**
  with a keyword, subtype, or range. Subtype and combat stats must match the same
  face. Choose **Variable** for values such as `1+*`.
- Tap the sort icon to change the order. In **Sets**, search by name or
  code, choose a universe, or sort by year or completion. Open an album
  to see all your versions in collector number order. Three versions of
  number 7a count once toward completion. Until the desktop knows the set
  size, you'll see only the owned count.

### Read a card or zoom in

Tap the **name** to open card details. Swipe left or right to follow the
gallery order. Each half of a split card has its own name, mana cost, type,
and English rules when available. Both share the artwork and copy count.
Artist credits appear below the card. Links to other versions and related
cards include everything you own, even cards hidden by filters.

Tap the **picture** to see it full screen. Pinch or double-tap to zoom,
then drag to pan. Tap **×** or press Back to close. Text is available
before images finish downloading. The phone gets small previews from the
desktop cache first, then sharper ones when available and space permits.
Zoom uses the best saved preview offline. A label marks reference images
in another language.

### Check copies, decks, and prices

The number beside the picture counts copies of that language and finish.
Below it are the rarity and type icons from **Summary**. A rainbow border
marks Foil and a separate icon marks Etched.

**Decks** shows decks created on the desktop. **⋮ → Activity** shows the
original counts for each addition, including batches later undone. Manage
deck membership and undo additions on the desktop.

Choose a [price source](collection.md#how-price-estimates-work) in
**Settings → Prices** on your computer. The next sync brings over the
selected market, saved unit prices, and quote dates. Totals cover the whole
collection, set, or deck and show how many copies have prices.

## Add a card or change a quantity

- **New card** — Tap the round **+** at the bottom right of **Collection**.
  Enter the card name, language, finish, and quantity. Leave the set code
  or collector number blank if unknown.
- **Existing card** — Open its details. Tap **+** or **−** for an immediate
  change, or tap the count, enter a quantity, and choose **Save**. If the
  tile groups several entries, choose the one to change.
- **Last copy** — Check the linked decks before confirming removal.
  Changing a quantity affects every deck that uses that version. Removing
  the last copy removes those links. Other languages and finishes stay.

Changes appear on the phone immediately and wait for your next sync.

## Sync changes with your computer

1. Reconnect both devices to the same private network. Make sure
   **Share collection** is on in desktop Settings.
2. Tap the sync icon on your phone to review changes. Opening this screen
   sends nothing. Use **Cancel change** to drop an unsent edit.
3. Tap **Sync now** to send edits and download desktop changes. Retry if
   interrupted. Edits made during the transfer may need another sync.

### If both devices changed the same card

Under **Needs review**, compare the original, phone, and desktop counts.
Choose **Keep desktop version** or **Use phone quantity**, then sync again.
For a removal, check the current desktop count before choosing **Remove
variant**. A quantity edit can't recreate a deleted entry.

After restoring a desktop backup, sync to get the restored collection and
review queued edits before sending them. If an older desktop only supports
downloads, the phone keeps edits until you update the desktop and sync
again. Downloads may pause while a previous addition awaits confirmation
so the phone won't count it twice.

### If the phone cannot find the computer

An address change alone doesn't require another QR code. Enable sharing on
the computer's new address. Android tries the last address first, then
searches the network. Allow local network access if prompted.

If discovery fails, tap **Enter desktop address** in **Sync**. Copy the
IPv4 address and port from **Android collection sharing** on the computer.
If the desktop key changed, verify the computer before pairing again.

## Scan a stack from one set

[Pair your phone](#pair-your-phone) once. If the scanner still asks for
a second QR code, update both apps. You need the local network to load
the set and send the draft. You can scan offline in between.

1. **Computer** — Open the album in **Sets**. If it's missing, [add one card
   from the set](../README.md#add-your-first-card) first. Once the card list
   downloads, choose **Receive from Android → Start receiving**.
2. **Phone** — Open **Scanner → Load set** and check the set name. Tap
   **Scan card**. Hold the card upright with the collector number in focus.
3. Check the match, language, and finish. Tap **Add to draft** and repeat
   for the rest of the stack. Photos stay in memory on the phone.
4. Tap **Send draft** while the computer is receiving. The receiver stops
   after ten minutes or when you close its screen. If needed, start it
   again for the same set and retry. The phone keeps the batch until the
   computer confirms it. Retrying won't add the copies twice.

Starting the receiver shares only that set's card list with paired phones.
To see the new copies on your phone, turn on **Share collection** on the
computer and tap **Sync now** on the phone.

When you select a card, the scanner shows your offline copies of that set
and collector number by language, finish, and storage location. Counts
include pending collection edits and exclude the scanner draft.

If a printing or finish is missing after **Refresh set**, use **Edit**
on the flagged row to choose a replacement. A batch still awaiting
confirmation retries with its original entries.

## Customize the phone app

Open **⋮ → Settings**, or tap the gear during setup or in **Sync**.
Choose **System**, **Light**, or **Dark** and select English, Deutsch, or
Русский. Adjust text from 80% to 140% of your Android text size. These
preferences stay on the phone and leave card languages unchanged.

Open **Settings → About** to check the installed version, visit the project
on GitHub, or read the app and scanner model licenses offline.

## Clear local data or reconnect

Open **Settings → Connection and offline data**.

- **Clear cached images** frees the space shown under **Image cache**.
  Cards and pending changes stay on the phone. The next sync can download
  missing images again.
- **Remove offline collection** removes downloaded cards and images from
  this phone. Finish or cancel pending changes first. Pairing stays in
  place so you can sync again.
- **Clear saved connection** forgets this phone's pairing. Local cards
  and edits stay on the phone. Pair again with the original collection
  to send pending changes.

These controls leave the scanner draft intact. Clearing all app storage in
Android settings also deletes unsent work and the scanner draft.

**Lost your phone?** In **Android collection sharing** on the computer,
choose **Revoke access**. This blocks future syncs. It can't erase the
offline copy on the lost phone.
