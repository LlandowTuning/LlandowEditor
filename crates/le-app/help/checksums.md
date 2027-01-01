# Checksums

This page covers checksum blocks: how to define them, check them and correct them. Two things matter before anything else.

- No ECU-specific checksum routine is built in. You define the blocks yourself, or a plugin or extension supplies a method. See [Extensions, plugins and online services](extensions.md).
- A result holds only for the exact bytes it was worked out on. The editor checks built-in blocks again by itself after an edit. It never corrects anything by itself.

## Where it is

Open the **Project** tab > **Integrity** > **Checksums**. A project must be open.

The status bar shows the state of the working copy. Click it to open **Checksums**.

| Status bar | Meaning |
|---|---|
| no checksum blocks | This memory has no blocks, so nothing is checked |
| checksums unchecked | The blocks of this working copy have not been checked |
| checksums changed, not checked | Bytes that a block covers, or a stored checksum, changed since the last check |
| checking checksums… | A check is running |
| checksums OK | Every block passed its last check |
| checksums: 1 wrong, 1 unknown | A block is wrong or could not be checked |

Hold the pointer over the indicator to see how many blocks are wrong and which ones.

### After an edit

If you change a byte that a checksum block covers, or the stored checksum itself, the indicator says "checksums changed, not checked" straight away. About a second after you stop editing, the editor checks the blocks again in the background and shows the result. Edits elsewhere in the file leave the result alone. Undoing back to the checked bytes brings the result back.

The automatic check does not run for a block that uses a method of a plugin or an extension. For those, press **Verify**. To switch the automatic check off, untick **Check again by itself after an edit** in the **Checksums** window.

Switching memory or version, and adding, editing or removing a block, return the state to unchecked.

## Built-in algorithms

The built-in choices are generic. None is claimed for a particular ECU.

- Sums of bytes: 8-bit, 16-bit and 32-bit.
- Sums of words: 16-bit sum of 16-bit words, 32-bit sum of 16-bit words and 32-bit sum of 32-bit words, in HiLo or LoHi order.
- **Multipoint block (Bosch-style, sum and complement)**. It stores the value followed by an inverted copy.
- CRCs: CRC-16/ARC, CRC-16/IBM-3740 (CCITT-FALSE), CRC-16/XMODEM, CRC-16/KERMIT, CRC-16/MODBUS, CRC-32/ISO-HDLC, CRC-32/BZIP2, CRC-32/MPEG-2 and CRC-32/ISCSI (CRC-32C).

Methods from plugins and extensions appear in the same list, under **From plugins and extensions**, above **Built in**. A method that is not ready is listed but cannot be chosen.

## Define a block

1. In the hex view, select the bytes the checksum covers. Leave out the bytes that store it.
2. Open **Checksums**. The form is headed **New block over the selection**.
3. Fill in **Name** if you want one.
4. Choose the **Algorithm**.
5. For a built-in sum, choose **Stored**: **as is**, **inverted (ones' complement)** or **negated (two's complement)**.
6. Type the offset in **Stored at (hex)**, or press **After selection** to put the checksum directly after the selected bytes.
7. Choose the **Byte order**: **HiLo** or **LoHi**.
8. Press **Add block**. The button also names the range it will cover.

A storage offset that is not a hex number, or that runs past the end of the file, is refused.

Blocks are saved with the project, separately for each memory. The window follows the active memory.

## The block table

Each row of the table has three buttons.

| Button | What it does |
|---|---|
| **Edit** | Opens **Edit checksum block**. Change **Covered ranges (hex, inclusive)** or press **Use selection**, then **Save block** or **Cancel changes** |
| **Review fix** | Shows the bytes a correction of this block would write, before and after, with **Cancel** and **Apply correction** |
| **Remove** | Deletes the block at once. It asks nothing |

## Verify

Press **Verify** to check every block against the bytes as they are now. The **State** column then shows **OK**, **wrong** or **cannot be checked**. Hold the pointer over **wrong** to see the stored value and the value it should be.

A check runs when you press **Verify**, after a correction, from **Preflight**, and by itself after an edit, as described above.

## Correct

Press **Correct** to write the right values into the file. It writes at once and does not ask first. The whole correction is one undo step: press {key:undo} to take it back. The blocks are then verified again.

Correction is all or nothing. If any block cannot be checked, or two blocks store their checksum in the same place, nothing is written. The message is **Checksum correction refused. No bytes changed.** followed by the block and the reason. When no block is wrong the message is **checksums: nothing to correct**.

## Blocks from a table

Some ECUs list their multipoint blocks in a table in the file. **Blocks from a table…** adds those blocks in one go. The editor does not look for the table: where it is and its base address depend on the ECU.

1. Fill in **Table starts at (hex, in the file)**, **Number of entries** and **Base address (hex)**. The base address is 0 if the table holds file offsets.
2. Read the preview. It shows each block, or why an entry is refused.
3. Add the blocks.

The blocks start unchecked and no byte of the file is changed. The add can be undone from the **Checksums** window.

## Profiles

A profile keeps the blocks you set up for one file under a name, to set them up again in the next file of the same ECU. A profile's offsets are fixed, so it suits one layout of file.

- **Profiles** > **Save as profile…**: type a **Profile name** and press **Save profile**.
- **Profiles** > **Apply profile…**: choose a profile. The editor checks it against the open file first. It says whether this is very likely the right profile, and lists any block that does not fit. If none of the checksums is right, it asks for an extra tick. Then press the add button.
- **Profiles** > **Profile list…**: rename, delete, export and import profiles.

Applying a profile only sets up the blocks. It corrects no checksum and writes no byte of the file. **Undo applying the profile** takes the added blocks out again in one step. Profiles are kept on this computer.

## Edits outside the covered bytes

Two tick boxes appear once a block exists.

- **Warn before editing outside checksum coverage** checks each edit before it is applied, including map edits and pastes. If changed bytes fall outside every block, the window **Edit outside checksum coverage?** opens. Choose **Cancel edit** or **Apply once**. The bytes that store a checksum do not count as outside.
- **Show checksum coverage** shades the covered bytes in the hex view and outlines where the checksums are stored. It is for display only and is off at first.

## Calculator

**Calculator…** opens **Checksum calculator** on the current selection.

1. Check **Ranges (hex, inclusive)**, for example `10-1F, 40-55`.
2. Press **Calculate**, or **Calculate selection** to use the selection in the hex view.
3. Read the table. For each built-in algorithm it shows the **Result** and up to five places in the file where that value is stored, or **not found**.
4. Press **Use…** beside a match. The calculator closes and the block form is filled in for you to review and add.

The calculator writes nothing to the file.

## Read-only projects

In a read-only project you can press **Verify** on the saved blocks. You cannot add, edit or correct blocks.

## At export

A wrong checksum does not stop an export. See [Exports and reports](exports.md).
