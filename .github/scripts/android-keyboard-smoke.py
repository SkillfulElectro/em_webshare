"""Drive the signed APK and check the Android keyboard and system clipboard.

OCR locates egui controls that aren't exposed in Android's view hierarchy
and confirms a persistent notice is visible during an input-method check.
"""

import csv
import io
import json
import re
import shlex
import ssl
import struct
import subprocess
import sys
import time
import urllib.request
import uuid

from PIL import Image, ImageOps

PACKAGE = "com.FC.EmWebShare"
CLIPBOARD_PROBE = "org.emwebshare.clipboardprobe/.ClipboardProbe"
SIGNAL_PILL = (212, 244, 78)
# Normal, hover and pressed primary fills in the dark and light themes.
SIGNAL_PRIMARY = {
    (162, 155, 255), (184, 178, 255), (140, 132, 245),
    (75, 59, 255), (97, 82, 255), (58, 43, 224),
}


def screen_size():
    """Use the emulator's own display size; a forced size can differ from the
    AVD and put taps in the wrong place."""
    out = adb("shell", "wm", "size").decode()
    match = re.search(r"(\d+)x(\d+)", out.splitlines()[-1])
    if not match:
        raise AssertionError(f"cannot read screen size: {out!r}")
    return int(match.group(1)), int(match.group(2))


def adb(*args, check=True):
    return subprocess.run(
        ["adb", *args], stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        check=check, timeout=90,
    ).stdout


def screenshot(name):
    data = adb("exec-out", "screencap", "-p")
    with open(f"keyboard-smoke-{name}.png", "wb") as file:
        file.write(data)
    return data


def check_system_clipboard(expected, *, pattern=False):
    """Read Android's primary clip from a different foreground app."""
    token = uuid.uuid4().hex
    command = ["am", "start", "-W", "-n", CLIPBOARD_PROBE,
               "--es", "expected", expected, "--ez", "pattern", str(pattern).lower(),
               "--es", "token", token]
    launch = adb("shell", shlex.join(command))
    if b"Status: ok" not in launch:
        raise AssertionError(launch.decode(errors="replace"))
    for _ in range(8):
        logs = adb("logcat", "-d", "-s", "EMWSClipboardSmoke:I", "-v", "raw").decode()
        match = re.search(rf"^{token}: (true|false)$", logs, re.MULTILINE)
        if match:
            if match[1] != "true":
                raise AssertionError(f"the second app did not read {expected!r} from the system clipboard")
            print(f"second app read {expected!r} from the Android clipboard", flush=True)
            time.sleep(0.7)  # The probe finishes and returns focus to EMWebShare.
            return
        time.sleep(0.3)
    raise AssertionError("the clipboard probe did not get window focus")


def tap_dock_after_copy(tab):
    # On Android 13+, SystemUI's clipboard preview sits over the bottom dock.
    # Let it time out before tapping there so we don't launch Quick Share.
    if int(adb("shell", "getprop", "ro.build.version.sdk").strip()) >= 33:
        time.sleep(7)
    # The active tab is wider, so find this tab where the dock is now.
    point = find_dock()[tab]
    adb("shell", "input", "tap", *map(str, point))


def find_dock(*, keyboard=False, tries=20):
    """Locate the tabs, waiting out a system toast that can cover them."""
    for attempt in range(tries):
        try:
            return dock_buttons(screenshot("dock"), keyboard=keyboard)
        except AssertionError:
            if attempt == tries - 1:
                raise
            time.sleep(0.5)


def tap_tab(tab, *, keyboard=False):
    point = find_dock(keyboard=keyboard)[tab]
    adb("shell", "input", "tap", *map(str, point))
    return point


def words(png=None, *, psm="11"):
    tsv = subprocess.run(
        ["tesseract", "stdin", "stdout", "--psm", psm, "tsv"],
        input=png if png is not None else screenshot("screen"), stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL, check=True, timeout=30,
    ).stdout.decode()
    return [row for row in csv.DictReader(io.StringIO(tsv), delimiter="\t") if row["text"].strip()]


def word_center(word):
    return (int(word["left"]) + int(word["width"]) // 2,
            int(word["top"]) + int(word["height"]) // 2)


def phrase_point(png, phrase):
    labels = words(png)
    # Tesseract can pick up a button border as punctuation next to its label.
    def label_text(word):
        return re.sub(r"^\W+|\W+$", "", word["text"].casefold())

    for left, right in zip(labels, labels[1:]):
        if (label_text(left), label_text(right)) == phrase and all(
            left[key] == right[key] for key in ("block_num", "par_num", "line_num")
        ):
            return word_center(left)
    return None


def dock_buttons(png, active=None, *, keyboard=False):
    """Locate the four floating tabs from the single selected pill."""
    image = Image.open(io.BytesIO(png)).convert("RGB")
    width, height = image.size
    pixels = image.load()
    rows = []
    cutoff = int(height * (0.36 if keyboard else 0.84))
    for y in range(height - 1, cutoff, -1):
        span = [x for x in range(width) if pixels[x, y] == SIGNAL_PILL]
        if len(span) >= 10:
            rows.append((y, span[0], span[-1]))
        elif rows:
            break
    if len(rows) < 8:
        raise AssertionError("selected floating tab not found")
    _, left, right = max(rows, key=lambda row: row[2] - row[1])
    center_y = (rows[0][0] + rows[-1][0]) // 2
    scale = (rows[0][0] - rows[-1][0] + 1) / 56  # 68pt dock, inset 6pt vertically
    active_x = (left + right) / 2
    # The active tab is two units wide (minus 3pt of inset each side); the other
    # three are one unit. Adjacent inactive centres are one unit apart and an
    # inactive centre is 1.5 units from the active one.
    unit = (right - left + 1) / 2 + 3 * scale
    if active is None:
        # The row is centred, so the pill's offset from the middle gives its tab.
        active = min(3, max(0, round((active_x - (width - 1) / 2) / unit + 1.5)))
    centers = []
    for index in range(4):
        if index < active:
            centers.append(round(active_x - 1.5 * unit - (active - 1 - index) * unit))
        elif index == active:
            centers.append(round(active_x))
        else:
            centers.append(round(active_x + 1.5 * unit + (index - active - 1) * unit))
    if abs(active_x + (1.5 - active) * unit - (width - 1) / 2) > 6 * scale:
        raise AssertionError("expected a centered row with only the active tab highlighted")
    icon_radius = round(11 * scale)
    # The tray follows the appearance: dark in the dark theme, light in the light one.
    probe = next(x for index, x in enumerate(centers) if index != active)
    sample = pixels[probe, center_y + round(24 * scale)]
    light_tray = min(sample) >= 215
    for index, center_x in enumerate(centers):
        # Inactive icons are light strokes on the dark tray; the active icon and
        # its label are dark strokes on the lime pill.
        if index == active:
            stroke = lambda pixel: max(pixel) <= 70
            reach = round(unit - 8 * scale)  # stay inside the lime pill
        elif light_tray:
            stroke = lambda pixel: max(pixel) <= 150
            reach = icon_radius
        else:
            stroke = lambda pixel: min(pixel) >= 110
            reach = icon_radius
        if sum(stroke(pixels[x, y])
               for x in range(max(0, center_x - reach), min(width, center_x + reach + 1))
                for y in range(center_y - round(12 * scale), center_y + round(12 * scale))) < 8:
            raise AssertionError(f"missing tab icon near x={center_x}")
    tray = sample
    if light_tray:
        if not all(215 <= channel <= 255 for channel in tray):
            raise AssertionError(f"missing light tray behind the tabs: {tray}")
    elif not (all(14 <= channel <= 60 for channel in tray) and tray[2] >= tray[0] - 2):
        raise AssertionError(f"missing dark tray behind the tabs: {tray}")
    return [(x, center_y) for x in centers]


def update_button_visible(png, bottom):
    """Read the dark button label separately from the page's light text."""
    image = Image.open(io.BytesIO(png)).convert("RGB")
    pixels = image.load()
    rows = []
    for y in range(round(image.width * .45), bottom):
        span = [x for x in range(image.width) if pixels[x, y] in SIGNAL_PRIMARY]
        if len(span) >= image.width * .45:
            rows.append((y, span[0], span[-1]))
    if not rows:
        return False
    _, left, right = max(rows, key=lambda row: row[2] - row[1])
    top, bottom = rows[0][0], rows[-1][0] + 1
    width, height = right - left + 1, bottom - top
    if not image.width * .06 <= height <= image.width * .23:
        return False

    # Crop inside the rounded corners and leave out the trailing arrow.
    label = image.crop((left + round(width * .04), top + round(height * .20),
                        right - round(width * .18), bottom - round(height * .20)))
    enlarged = label.resize((label.width * 3, label.height * 3), Image.Resampling.BICUBIC)
    buffer = io.BytesIO()
    enlarged.save(buffer, format="PNG")
    text = " ".join(word["text"].lower() for word in words(buffer.getvalue(), psm="7"))
    return "check for updates" in text


def host_start_button(png, bottom):
    """The mint Start button spans the card; the HTTPS switch does not."""
    image = Image.open(io.BytesIO(png)).convert("RGB")
    rows = []
    for y in range(round(image.width * .42), bottom):
        span = [x for x in range(image.width) if image.getpixel((x, y)) in SIGNAL_PRIMARY]
        if len(span) >= image.width * .55:
            rows.append(y)
    if not rows or not image.width * .09 <= rows[-1] - rows[0] <= image.width * .20:
        return None
    return image.width // 2, (rows[0] + rows[-1]) // 2


def check_about(width, height, about_button):
    """Check updates, then scroll to the project links on compact screens."""
    adb("shell", "input", "tap", *map(str, about_button))
    for _ in range(5):
        time.sleep(0.5)
        png = screenshot("about")
        bottom = int(height * 0.84)
        if "updates" in screen_labels(png, 0, bottom) and update_button_visible(png, bottom):
            break
    else:
        raise AssertionError("About tab did not show its update controls")

    for _ in range(4):
        labels = screen_labels(screenshot("about-links"), 0, int(height * 0.86))
        if {"project", "source", "license"} <= set(labels):
            return
        x = str(int(width * 0.90))
        adb("shell", "input", "swipe", x, str(int(height * 0.78)),
            x, str(int(height * 0.44)), "450")
        time.sleep(0.7)
    raise AssertionError("About tab did not show its project links after scrolling")


def connect_button(png):
    """Find the green primary button at the bottom of the Connect form.
    Require a button-sized fill so a clipped edge or navigation accent does
    not count. Sparse OCR can skip both the button and the switch above it."""
    image = Image.open(io.BytesIO(png)).convert("RGB")
    width, height = image.size
    tabs = dock_buttons(png, active=2)
    x = round(width * .68)
    candidates = []
    for y in range(int(height * 0.18), tabs[2][1] - int(width * 0.09)):
        # Sample between the centered label and the trailing arrow.
        green_pixels = 0
        for column in range(x - 12, x + 13):
            green_pixels += image.getpixel((column, y)) in SIGNAL_PRIMARY
        if green_pixels >= 18:
            candidates.append(y)
    if len(candidates) < max(16, width * .035) or candidates[-1] - candidates[0] > width * .18:
        return None
    return x, (candidates[0] + candidates[-1]) // 2


def host_certificate_button(png):
    """Read the Connect disclosure label without the shield or chevron."""
    image = Image.open(io.BytesIO(png))
    left, top = round(image.width * .18), round(image.height * .08)
    crop = image.crop((left, top, round(image.width * .70), round(image.height * .84)))
    scale = 3
    enlarged = crop.resize((crop.width * scale, crop.height * scale), Image.Resampling.BICUBIC)
    buffer = io.BytesIO()
    enlarged.save(buffer, format="PNG")
    point = phrase_point(buffer.getvalue(), ("host", "certificate"))
    if point:
        x, y = point
        return left + round(x / scale), top + round(y / scale)
    return None


def approval_toast(png):
    """Find the copy region of the persistent toast above the dock."""
    image = Image.open(io.BytesIO(png))
    dock_y = dock_buttons(png, active=2)[2][1]
    width = image.width
    top = max(0, dock_y - round(width * .44))
    crop = image.crop((0, top, width, dock_y - round(width * .12)))
    enlarged = crop.resize((crop.width * 3, crop.height * 3), Image.Resampling.BICUBIC)
    buffer = io.BytesIO()
    enlarged.save(buffer, format="PNG")
    for word in words(buffer.getvalue(), psm="6"):
        if "approval" in word["text"].lower():
            x, y = word_center(word)
            return x // 3, top + y // 3
    return None


def room_field_point(png, password_label, field):
    """Find both horizontal edges of the input next to the password label.

    The label alone can be visible when the keyboard clips the password box.
    A tap based only on its offset can land on Nearby and close the keyboard.
    """
    image = Image.open(io.BytesIO(png)).convert("RGB")
    width, height = image.size
    top = int(password_label["top"])
    bottom = top + int(password_label["height"])
    # Allow for the taller Connect fields and their spacing from the label.
    search_height = max(80, round(width * .22))
    start, end = (top - search_height, top - 2) if field == "address" \
        else (bottom, bottom + search_height)
    columns = [width * i // 20 for i in range(5, 17)]
    outlines = [(76, 76, 94), (196, 191, 255)]  # OUTLINE and FOCUS in the dark native palette

    def is_outline(pixel):
        return any(all(abs(a - b) <= 6 for a, b in zip(pixel, outline)) for outline in outlines)

    edges = [y for y in range(max(0, start), min(height, end))
             if sum(is_outline(image.getpixel((x, y))) for x in columns) >= len(columns) - 1]
    # Take the complete box closest to the label above/below it.
    pairs = list(zip(edges, edges[1:]))
    if field == "address":
        pairs.reverse()
    for upper, lower in pairs:
        if 12 <= lower - upper <= max(60, round(width * .16)):
            return word_center(password_label)[0], (upper + lower) // 2
    return None


def find_room_field(field, tries=10, capture="screen"):
    """The password label anchors both fields as the form scrolls."""
    for _ in range(tries):
        png = screenshot(capture)
        labels = words(png)
        for index, word in enumerate(labels):
            if word["text"].lower().rstrip(":.") != "password":
                continue
            # With a tall IME, the label and the top edge can scroll out
            # while the empty field's placeholder is still tappable.
            hint = labels[max(0, index - 2):index]
            if ([part["text"].lower() for part in hint] == ["enter", "room"]
                    and all(part[key] == word[key] for part in hint
                            for key in ("block_num", "par_num", "line_num"))):
                point = word_center(word) if field == "password" else None
            else:
                point = room_field_point(png, word, field)
            if point is None:
                continue
            return point
        time.sleep(0.5)
    return None


def tap_room_field(field, tries=10, capture="screen"):
    point = find_room_field(field, tries, capture)
    if point is None:
        return False
    x, y = point
    print(f"tap {field} field at {x},{y}", flush=True)
    adb("shell", "input", "tap", str(x), str(y))
    return True


def reveal_address(width, height):
    # Focusing the password can leave the Connect form scrolled after Back.
    # Drag down on the form padding to bring the address back into view.
    x = str(round(width * .10))
    for _ in range(5):
        point = find_room_field("address", tries=1)
        if point is not None:
            return point
        adb("shell", "input", "swipe", x, str(round(height * .22)),
            x, str(round(height * .69)), "450")
        time.sleep(0.7)
    raise AssertionError("could not scroll back to the room address")


def tap_address(width, height):
    point = reveal_address(width, height)
    print(f"tap address field at {point[0]},{point[1]}", flush=True)
    adb("shell", "input", "tap", *map(str, point))


def tap_password(width, height):
    """Scroll the password field into view when the keyboard clips it."""
    # The gutter inside the form avoids dragging from an editable field.
    x = str(round(width * .10))
    for attempt in range(7):
        if tap_room_field("password", tries=1, capture=f"find-password-{attempt}"):
            return
        with open(f"keyboard-smoke-find-password-{attempt}.png", "rb") as frame:
            certificate = host_certificate_button(frame.read())
        # If the certificate row has reached the top, the password is above
        # the viewport. Reverse direction instead of scrolling farther down.
        start, end = (.25, .31) if certificate and certificate[1] < height * .25 else (.38, .32)
        adb("shell", "input", "swipe", x, str(round(height * start)),
            x, str(round(height * end)), "650")
        time.sleep(0.7)
    raise AssertionError("password field could not be scrolled into view")


def tap_fraction(width, height, fx, fy, name):
    x, y = int(width * fx), int(height * fy)
    print(f"tap {name} at {x},{y}", flush=True)
    adb("shell", "input", "tap", str(x), str(y))


def input_state():
    return adb("shell", "dumpsys", "input_method").decode(errors="replace")


def wait_for(predicate, description, seconds=12):
    started = time.monotonic()
    while time.monotonic() - started < seconds:
        state = input_state()
        if predicate(state):
            print(f"{description} after {time.monotonic() - started:.2f}s", flush=True)
            return state
        time.sleep(0.25)
    screenshot("failure")
    keep = re.compile(r"mInputShown|mServedView|mCurId|TextBox|mCurFocusedWindow|ImeWindowVis|"
                      r"CurClient|mBound|curMethod|ShowRequested|mSystemReady|mActive|"
                      r"mCurToken|mImeWindowVis|mCurMethodId|InputMethod")
    # `dumpsys input_method` can fail to print the client state on some
    # emulator images; keep the first part of the dump to see what it gave.
    with open("keyboard-smoke-ime.txt", "w") as file:
        file.write(state)
    raise AssertionError(f"{description} never happened; see keyboard-smoke.log")


def serving_our_editor(state):
    return bool(re.search(r"mServedView=\S*ShareActivity", state))


def shown(state, visible):
    return bool(re.search(rf"\bmInputShown={str(visible).lower()}\b", state))


def editing_room_field(state, field):
    if not shown(state, True) or not serving_our_editor(state):
        return False
    match = re.search(r"(?:mCurrentTextBoxAttribute|mCurrentEditorInfo):\s*"
                      r"inputType=0x([0-9a-f]+) imeOptions=0x([0-9a-f]+)", state, re.I)
    if match is None:
        return False
    input_type = int(match[1], 16)
    private = bool(int(match[2], 16) & 0x1000000)
    if private != (field == "password"):
        return False
    if field == "multiline":
        return (input_type & 0x2000f) == 0x20001 and not (input_type & 0x80000)
    return (input_type & 0xfff) == (0x81 if field == "password" else 0x01)


def chat_send_button(png, dock_y):
    """Locate the mint Send button at the right edge, above the keyboard."""
    image = Image.open(io.BytesIO(png)).convert("RGB")
    width = image.width
    rows = []
    for y in range(max(0, dock_y - round(width * .40)), dock_y - round(width * .09)):
        span = [x for x in range(int(width * 0.78), width)
                if image.getpixel((x, y)) in SIGNAL_PRIMARY]
        if len(span) >= 18 and span[-1] - span[0] >= 24:
            rows.append((y, span[0], span[-1]))
    if len(rows) < max(14, width * .028) or rows[-1][0] - rows[0][0] > width * .20:
        return None
    _, left, right = max(rows, key=lambda row: row[2] - row[1])
    return (left + right) // 2, (rows[0][0] + rows[-1][0]) // 2


def chat_copy_button(png, send_y, *, incoming=False):
    """Locate the bottommost Copy icon, belonging to the latest message.

    The icon has no tile: it is drawn in the primary colour straight on the
    bubble, so look for primary-coloured pixels on the bubble's right side."""
    image = Image.open(io.BytesIO(png)).convert("RGB")
    width = image.width
    pixels = image.load()
    start = width // 2 if incoming else width * 3 // 4
    targets = ((162, 155, 255), (75, 59, 255))

    def row_hits(y):
        return [
            x for x in range(start, width)
            if any(all(abs(a - b) <= 32 for a, b in zip(pixels[x, y], t)) for t in targets)
        ]

    for y in range(send_y - round(width * .12), 0, -1):
        hits = row_hits(y)
        if len(hits) < 2:
            continue
        top, xs, gap = y, list(hits), 0
        for above in range(y - 1, max(0, y - round(width * .08)), -1):
            more = row_hits(above)
            if more:
                top, gap = above, 0
                xs += more
            else:
                gap += 1
                if gap > 2:
                    break
        if max(xs) - min(xs) < width * .10:
            return (min(xs) + max(xs)) // 2, (top + y) // 2
    return None


def screen_labels(png, top, bottom):
    image = Image.open(io.BytesIO(png)).convert("L")
    crop = image.crop((0, top, image.width, bottom))
    enlarged = crop.resize((crop.width * 2, crop.height * 2), Image.Resampling.BICUBIC)
    buffer = io.BytesIO()
    enlarged.point(lambda level: 0 if level >= 130 else 255).save(buffer, format="PNG")
    return [word["text"].lower().strip(".,:;|") for word in words(buffer.getvalue())]


def composer_words(png, send):
    """Read only the draft, excluding borders, tab labels, and Send."""
    image = Image.open(io.BytesIO(png)).convert("L")
    width = image.width
    left, right = round(width * .11), send[0] - round(width * .16)
    top, bottom = send[1] - round(width * .07), send[1] + round(width * .03)
    crop = image.crop((left, top, right, bottom))
    crop = crop.resize((crop.width * 3, crop.height * 3), Image.Resampling.BICUBIC)
    crop = crop.point(lambda level: 0 if level >= 130 else 255)
    buffer = io.BytesIO()
    ImageOps.expand(crop, border=15, fill=255).save(buffer, format="PNG")
    return [(word["text"].lower(),
             (left + word_center(word)[0] // 3 - 5, top + word_center(word)[1] // 3 - 5))
            for word in words(buffer.getvalue(), psm="7")]


def check_chat_keyboard(chat_tab, connect_tab):
    chat_tab = tap_tab(1)
    for _ in range(5):
        time.sleep(0.5)
        labels = words(screenshot("chat"))
        hint = next((word for word in labels
                     if word["text"].lower().startswith(("write", "message"))
                     and chat_tab[1] * 0.72 < int(word["top"]) < chat_tab[1]), None)
        if hint is not None:
            adb("shell", "input", "tap", *map(str, word_center(hint)))
            break
    else:
        raise AssertionError("chat composer was not visible above the dock")
    wait_for(lambda s: editing_room_field(s, "multiline"), "chat opens a multiline keyboard")
    for message in ("Hello", "Again"):
        adb("shell", "input", "text", message)
        for _ in range(5):
            time.sleep(0.5)
            png = screenshot("chat-draft")
            _, chat_with_keyboard, _, _ = dock_buttons(png, active=1, keyboard=True)
            point = chat_send_button(png, chat_with_keyboard[1])
            if point is not None:
                if not point[1] < chat_with_keyboard[1] < chat_tab[1]:
                    raise AssertionError("tabs must move above the keyboard and below the composer")
                adb("shell", "input", "tap", *map(str, point))
                break
        else:
            raise AssertionError("Send was not visible with the keyboard open")
        time.sleep(0.8)
        if not editing_room_field(input_state(), "multiline"):
            raise AssertionError("Send closed or switched the chat keyboard")
    for _ in range(5):
        time.sleep(0.5)
        png = screenshot("chat-sent")
        _, active_tab, _, _ = dock_buttons(png, active=1, keyboard=True)
        send = chat_send_button(png, active_tab[1])
        if send is None:
            continue
        composer_top = send[1] - round(Image.open(io.BytesIO(png)).width * .085)
        labels = screen_labels(png, 0, composer_top)
        copy = chat_copy_button(png, send[1])
        # A taller keyboard can clip the bubble header while its message and
        # Copy tile remain visible. Check both timestamps with the IME closed.
        if "again" in labels and copy is not None:
            print(f"tap Copy at {copy[0]},{copy[1]}", flush=True)
            adb("shell", "input", "tap", *map(str, copy))
            break
    else:
        raise AssertionError("the latest message and Copy should be visible with the keyboard open")
    time.sleep(0.8)
    screenshot("chat-copied")
    if not editing_room_field(input_state(), "multiline"):
        raise AssertionError("Copy closed or switched the chat keyboard")
    adb("shell", "input", "keyevent", "KEYCODE_PASTE")
    for _ in range(5):
        time.sleep(0.5)
        png = screenshot("chat-pasted")
        draft = dict(composer_words(png, send))
        if "again" in draft:
            break
    else:
        raise AssertionError("Copy and Paste did not put the latest message in the composer")
    if not editing_room_field(input_state(), "multiline"):
        raise AssertionError("Paste closed or switched the chat keyboard")
    # Hold the pasted word, then cut the selection. Cut must be enabled on the
    # first long press and remove the word without dismissing the editor.
    point = list(map(str, draft["again"]))
    adb("shell", "input", "swipe", *point, *point, "1200")
    for _ in range(5):
        time.sleep(0.5)
        menu = words(screenshot("chat-selection"), psm="11")
        cut = next((word for word in menu if word["text"].lower() == "cut"), None)
        if cut is not None:
            adb("shell", "input", "tap", *map(str, word_center(cut)))
            break
    else:
        raise AssertionError("long-pressing the draft did not show Cut")
    for _ in range(5):
        time.sleep(0.5)
        if "write" in dict(composer_words(screenshot("chat-cut"), send)):
            break
    else:
        raise AssertionError("Cut did not remove the selected draft")
    if not editing_room_field(input_state(), "multiline"):
        raise AssertionError("Cut closed or switched the chat keyboard")
    adb("shell", "input", "keyevent", "KEYCODE_BACK")
    wait_for(lambda s: shown(s, False), "Back closes the chat keyboard")
    for _ in range(8):
        time.sleep(0.6)
        png = screenshot("chat-closed")
        _, active_tab, _, _ = dock_buttons(png, active=1)
        send = chat_send_button(png, active_tab[1])
        if send is not None:
            composer_top = send[1] - round(Image.open(io.BytesIO(png)).width * .085)
            labels = screen_labels(png, 0, composer_top)
            if {"hello", "again"} <= set(labels) and labels.count("sent") >= 2:
                break
    else:
        raise AssertionError("both messages and their timestamps should appear in the conversation")
    print("both messages arrived with timestamps; Copy, Paste, and Cut kept the keyboard open", flush=True)
    check_system_clipboard("Again")
    # Use a different bubble so this assertion can't pass on the clip left
    # behind by Cut. The earlier keyboard-open paste exercises the other tile.
    for _ in range(5):
        png = screenshot("chat-closed-copy")
        # The probe's system paste toast briefly covers the dock after it exits.
        # The dock position was already verified with the keyboard closed.
        send = chat_send_button(png, active_tab[1])
        if send is not None:
            latest = chat_copy_button(png, send[1])
            first = chat_copy_button(png, latest[1]) if latest else None
            if first:
                adb("shell", "input", "tap", *map(str, first))
                break
        time.sleep(0.4)
    else:
        raise AssertionError("the first message's Copy tile was not visible")
    check_system_clipboard("Hello")
    tap_dock_after_copy(2)


def check_host_clipboard(files_tab):
    tap_dock_after_copy(0)
    for _ in range(6):
        time.sleep(0.5)
        point = host_start_button(screenshot("host-before-start"), files_tab[1] - 36)
        if point:
            adb("shell", "input", "tap", *map(str, point))
            break
    else:
        raise AssertionError("could not find Start sharing")
    for _ in range(10):
        time.sleep(0.5)
        png = screenshot("host-address")
        point = phrase_point(png, ("copy", "address"))
        if point:
            adb("shell", "input", "tap", *map(str, point))
            break
    else:
        raise AssertionError("could not find the host's Copy address button")
    check_system_clipboard(r"https://(?:[0-9]{1,3}\.){3}[0-9]{1,3}:8000/?", pattern=True)
    # The Android 13+ clipboard preview can also overlap controls in Files.
    if int(adb("shell", "getprop", "ro.build.version.sdk").strip()) >= 33:
        time.sleep(7)
    for _ in range(6):
        point = phrase_point(screenshot("host-certificate-closed"), ("host", "certificate"))
        if point:
            adb("shell", "input", "tap", *map(str, point))
            break
        time.sleep(0.5)
    else:
        raise AssertionError("could not find the running host's certificate section")
    time.sleep(0.5)
    for attempt in range(6):
        png = screenshot(f"host-certificate-open-{attempt}")
        point = phrase_point(png, ("copy", "certificate"))
        if point and phrase_point(png, ("save", "certificate")):
            adb("shell", "input", "tap", *map(str, point))
            break
        # Multiple advertised addresses can push the controls under the dock.
        width, height = Image.open(io.BytesIO(png)).size
        x = str(round(width * .10))
        adb("shell", "input", "swipe", x, str(round(height * .68)),
            x, str(round(height * .46)), "600")
        time.sleep(0.7)
    else:
        raise AssertionError("the running host's certificate actions were not visible")
    check_system_clipboard(
        r"-----BEGIN CERTIFICATE-----\r?\n(?:[A-Za-z0-9+/=]+\r?\n)+-----END CERTIFICATE-----\r?\n?",
        pattern=True,
    )


def check_multilingual_room_chat(chat_tab):
    message = "سلام دنیا 123\n你好 日本語 한국어\nTiếng Việt नमस्ते தமிழ் 👩🏽‍💻 😀"
    port = int(adb("forward", "tcp:0", "tcp:8000").strip())
    try:
        # The smoke room uses a newly generated local CA. This forwarded HTTPS
        # connection stays on the runner and goes only to the test emulator.
        request = urllib.request.Request(
            f"https://127.0.0.1:{port}/api/chat",
            json.dumps({"username": "علی 😀", "message": message}, ensure_ascii=False).encode(),
            headers={"Content-Type": "application/json"},
        )
        with urllib.request.urlopen(
            request, context=ssl._create_unverified_context(), timeout=15,
        ) as reply:
            if reply.status != 201:
                raise AssertionError(f"multilingual message was not accepted: {reply.status}")
    finally:
        adb("forward", "--remove", f"tcp:{port}")
    tap_dock_after_copy(1)
    for _ in range(8):
        time.sleep(0.6)
        png = screenshot("chat-multilingual")
        send = chat_send_button(png, chat_tab[1])
        copy = chat_copy_button(png, send[1], incoming=True) if send else None
        if not copy:
            continue
        # Look for the amber emoji above Copy, away from the app's green UI.
        image = Image.open(io.BytesIO(png)).convert("RGB")
        bottom = copy[1] - round(image.width * .025)
        top = max(0, bottom - round(image.width * .25))
        region = image.crop((0, top, image.width, bottom))
        if not any(r > 180 and g > 85 and r - b > 80 for r, g, b in region.getdata()):
            continue
        adb("shell", "input", "tap", *map(str, copy))
        check_system_clipboard(message)
        break
    else:
        raise AssertionError("the multilingual chat bubble did not show a color emoji above Copy")

    # Paste via the real Android clipboard, then follow the editing and Send
    # paths. Check the color in the draft itself, not in the history or IME.
    # Keep a color emoji at the caret too: a narrow display may scroll the
    # earlier emoji out of the fixed-height composer after the paste.
    draft = "سلام 123 👩🏽‍💻\n中文 日本語 한국어 Tiếng Việt नमस्ते தமிழ் 😀"
    adb("shell", shlex.join(["am", "start", "-W", "-n", CLIPBOARD_PROBE, "--es", "seed", draft]))
    time.sleep(0.6)
    x = round(Image.open(io.BytesIO(png)).width * .33)
    adb("shell", "input", "tap", str(x), str(send[1]))
    wait_for(lambda s: editing_room_field(s, "multiline"), "open the Unicode draft editor")
    adb("shell", "input", "keyevent", "KEYCODE_PASTE")
    for _ in range(8):
        time.sleep(0.5)
        png = screenshot("chat-multilingual-draft")
        _, dock, _, _ = dock_buttons(png, active=1, keyboard=True)
        send = chat_send_button(png, dock[1])
        if send is None:
            continue
        image = Image.open(io.BytesIO(png)).convert("RGB")
        w = image.width
        region = image.crop((round(w * .11), send[1] - round(w * .085),
                             round(w * .72), send[1] + round(w * .07)))
        if any(r > 180 and g > 85 and r - b > 80 for r, g, b in region.getdata()):
            adb("shell", "input", "tap", *map(str, send))
            break
    else:
        raise AssertionError("color emoji did not appear in the multilingual draft")
    time.sleep(0.6)
    if not editing_room_field(input_state(), "multiline"):
        raise AssertionError("sending the multilingual draft closed the keyboard")

    port = int(adb("forward", "tcp:0", "tcp:8000").strip())
    try:
        with urllib.request.urlopen(
            f"https://127.0.0.1:{port}/api/chat/history", context=ssl._create_unverified_context(), timeout=15,
        ) as reply:
            history = json.load(reply)
        if history["messages"][-1]["message"] != draft:
            raise AssertionError("sending the multilingual draft changed its logical text")
    finally:
        adb("forward", "--remove", f"tcp:{port}")


def light_fraction(png):
    """Share of the page area, below the status bar, painted with light surfaces."""
    image = Image.open(io.BytesIO(png)).convert("RGB")
    width, height = image.size
    pixels = image.load()
    light = total = 0
    for y in range(round(height * .10), round(height * .70), 4):
        for x in range(0, width, 4):
            total += 1
            light += min(pixels[x, y]) >= 200
    return light / total


def check_light_theme():
    """Follow Android's appearance both ways while the app keeps running."""
    if shown(input_state(), True):
        adb("shell", "input", "keyevent", "KEYCODE_BACK")
        time.sleep(1)
    for night, expect_light in (("no", True), ("yes", False)):
        adb("shell", "cmd", "uimode", "night", night)
        for _ in range(10):
            time.sleep(0.5)
            png = screenshot(f"night-{night}")
            if (light_fraction(png) > .4) == expect_light:
                break
        else:
            raise AssertionError(f"the app did not follow Android night mode {night!r}")
        # A notice from the earlier steps can cover a tab until it times out.
        for _ in range(20):
            try:
                dock_buttons(png)
                break
            except AssertionError:
                time.sleep(0.5)
                png = screenshot(f"night-{night}-dock")
        else:
            dock_buttons(png)
        print(f"app follows Android night mode {night!r}", flush=True)


def main(apk, clipboard_probe):
    adb("shell", "settings", "put", "secure", "show_ime_with_hard_keyboard", "1")
    # Also exercise launching and changing tabs with Android's Remove animations setting.
    adb("shell", "settings", "put", "global", "animator_duration_scale", "0")
    # The checks below read light text on the dark theme.
    adb("shell", "cmd", "uimode", "night", "yes")
    adb("shell", "input", "keyevent", "KEYCODE_WAKEUP")
    adb("shell", "wm", "dismiss-keyguard")
    adb("install", "-r", apk)
    adb("install", "-r", clipboard_probe)
    if int(adb("shell", "getprop", "ro.build.version.sdk").strip()) >= 33:
        adb("shell", "pm", "grant", PACKAGE, "android.permission.POST_NOTIFICATIONS")
    launch = adb("shell", "am", "start", "-W", "-n", f"{PACKAGE}/.ShareActivity", check=False)
    if b"Status: ok" not in launch:
        raise AssertionError(launch.decode(errors="replace"))
    time.sleep(4)
    # `wm size` reports the logical display, which can be half of the physical
    # pixels that screencap and `input tap` use. Measure the real image instead.
    width, height = screen_size()
    png = screenshot("screen")
    physical = struct.unpack(">II", png[16:24])
    width, height = max(width, physical[0]), max(height, physical[1])
    print(f"screen {width}x{height}", flush=True)

    files_tab, chat_tab, connect_tab, about_button = dock_buttons(png)
    check_about(width, height, about_button)
    check_chat_keyboard(chat_tab, connect_tab)
    time.sleep(1.5)
    screenshot("connect")

    # Find fields from their visible labels rather than stale screen
    # percentages; discovery and saved rooms change the form's vertical offset.
    tap_address(width, height)
    wait_for(lambda s: editing_room_field(s, "address"), "keyboard opens on first address tap")
    time.sleep(0.5)
    adb("shell", "input", "text", "host.example")
    time.sleep(0.5)

    # The editor must be live before typing. On a slow emulator the keyboard
    # can be shown a moment before Android finishes connecting it.
    time.sleep(1.0)
    with open("keyboard-smoke-ime.txt", "w") as file:
        file.write("== before typing ==\n" + input_state())
    # Typing must reach egui exactly once. OCR reads the painted field because
    # egui widgets are not in Android's view hierarchy. The password field is
    # empty, so the probe is the only word in it.
    tap_password(width, height)
    wait_for(lambda s: editing_room_field(s, "password"), "Android switches to the password editor")
    adb("shell", "input", "text", "probe")
    time.sleep(1.5)
    # Close the keyboard so the field is on screen for OCR, then read it.
    adb("shell", "input", "keyevent", "KEYCODE_BACK")
    time.sleep(1.5)
    text = " ".join(row["text"] for row in words(screenshot("typed"))).lower()
    if "probe" in text:
        raise AssertionError(f"password was shown as plain text: {text!r}")
    print("typing reaches the field; password stays masked", flush=True)

    # Back closes the keyboard but keeps the app alive.
    wait_for(lambda s: shown(s, False), "Back closes the keyboard")

    # The reported regression: tapping again must reopen the keyboard.
    tap_address(width, height)
    wait_for(lambda s: editing_room_field(s, "address"), "keyboard reopens on the address field")

    # Tap the gutter outside the form card. The content scrolls when the IME
    # opens, so the top-center point can land on "+ Connection" instead.
    tap_fraction(width, height, 0.0125, 0.18, "outside the form")
    wait_for(lambda s: shown(s, False), "tapping outside closes the keyboard")

    # And the field must still work afterwards.
    tap_address(width, height)
    wait_for(lambda s: editing_room_field(s, "address"), "keyboard opens after an outside tap")
    # The reported case: type in one field, close the keyboard, then type in
    # the next field. The address must still hold what was typed earlier.
    adb("shell", "input", "keyevent", "KEYCODE_BACK")
    wait_for(lambda s: shown(s, False), "Back closes the keyboard again")
    tap_password(width, height)
    wait_for(lambda s: editing_room_field(s, "password"), "keyboard opens on the password field")
    adb("shell", "input", "text", "secret123")
    time.sleep(1.5)
    adb("shell", "input", "keyevent", "KEYCODE_BACK")
    wait_for(lambda s: shown(s, False), "Back closes the password keyboard")
    reveal_address(width, height)
    final_png = screenshot("second")
    final_words = words(final_png)
    text = " ".join(row["text"] for row in final_words).lower()
    if "host" not in text or "example" not in text:
        raise AssertionError(f"first field lost its text: {text!r}")
    if "secret123" in text:
        raise AssertionError(f"password was shown as plain text: {text!r}")
    print("second field opens after closing the keyboard; password masked", flush=True)

    # host.example uses plain HTTP. Without approval, Connect raises a sticky
    # notice without sending a network request. The form must remain usable.
    # Give the certificate editor a long draft so the scroll check has room
    # to move even when the compact form fits almost entirely on screen.
    certificate = host_certificate_button(final_png)
    if certificate is None:
        raise AssertionError("host certificate section not found")
    if certificate[0] >= width * .31:
        raise AssertionError(f"Host certificate label is not left-aligned: {certificate}")
    adb("shell", "input", "tap", *map(str, certificate))
    for _ in range(5):
        time.sleep(0.5)
        pem = next((word for word in words(screenshot("find-certificate-editor"))
                    if word["text"].lower().strip("().") == "pem"), None)
        if pem is not None:
            adb("shell", "input", "tap", *map(str, word_center(pem)))
            break
    else:
        raise AssertionError("host certificate editor did not open")
    wait_for(lambda s: editing_room_field(s, "multiline"), "certificate editor opens the keyboard")
    adb("shell", "input", "keyevent", *(["KEYCODE_ENTER"] * 12))
    adb("shell", "input", "text", "ScrollFixture")
    time.sleep(0.5)
    adb("shell", "input", "keyevent", "KEYCODE_BACK")
    wait_for(lambda s: shown(s, False), "Back closes the certificate keyboard")
    # Use the padding left of the PEM editor. The right edge is the floating
    # scrollbar's hit area: dragging its thumb goes the opposite direction
    # from swiping the content, and tapping its track can jump to the end.
    scroll_x = str(round(width * .10))

    def scroll_to_connect():
        adb("shell", "input", "swipe", scroll_x, str(int(height * 0.72)),
            scroll_x, str(int(height * 0.43)), "450")
        time.sleep(0.7)

    for _ in range(4):
        png = screenshot("find-connect")
        button = connect_button(png)
        if button is not None:
            x, y = button
            print(f"tap Connect action at {x},{y}", flush=True)
            adb("shell", "input", "tap", str(x), str(y))
            break
        scroll_to_connect()
    else:
        raise AssertionError("Connect action could not be found above the navigation")

    def form_positions(png):
        # Password can be above the viewport when Connect and the certificate
        # draft are visible. Track the fixture and section headings instead.
        positions = {word["text"].lower(): int(word["top"]) for word in words(png)
                     if word["text"].lower() in {"scrollfixture", "saved", "nearby"}
                     and int(word["left"]) < width * .18
                     and int(word["height"]) >= width * .025}
        # The button's fill is a stable landmark even if OCR misses the short
        # monospaced draft or the toast covers the Saved rooms heading.
        button = connect_button(png)
        if button:
            positions["connect"] = button[1]
        certificate = host_certificate_button(png)
        if certificate:
            positions["certificate"] = certificate[1]
        return positions

    for _ in range(5):
        before_scroll = screenshot("toast-before-scroll")
        if approval_toast(before_scroll):
            break
        time.sleep(0.5)
    else:
        raise AssertionError("plain HTTP approval notice was not visible")
    before = form_positions(before_scroll)
    for attempt, (start, end) in enumerate(((.32, .54), (.54, .32))):
        adb("shell", "input", "swipe", scroll_x, str(round(height * start)),
            scroll_x, str(round(height * end)), "450")
        time.sleep(0.7)
        after_scroll = screenshot(f"toast-after-scroll-{attempt}")
        if not approval_toast(after_scroll):
            raise AssertionError("scrolling the form should leave the approval toast visible")
        after = form_positions(after_scroll)
        direction = 1 if end > start else -1
        if any(direction * (after[label] - before[label]) > 10
               for label in before.keys() & after.keys()):
            break
        before = after
    else:
        raise AssertionError(f"form did not scroll while the toast was visible: {before} -> {after}")
    print("form scrolls while the approval toast is visible", flush=True)
    for attempt in range(5):
        if tap_room_field("address", tries=1, capture=f"toast-return-{attempt}"):
            break
        adb("shell", "input", "swipe", scroll_x, str(round(height * .25)),
            scroll_x, str(round(height * .69)), "650")
        time.sleep(0.7)
    else:
        raise AssertionError("could not scroll back to the address field while the toast was visible")
    with open(f"keyboard-smoke-toast-return-{attempt}.png", "rb") as frame:
        if not approval_toast(frame.read()):
            raise AssertionError("the approval toast should still be visible before tapping the address")
    wait_for(lambda s: editing_room_field(s, "address"),
             "keyboard opens while a notice is visible")
    adb("shell", "input", "keyevent", "KEYCODE_BACK")
    wait_for(lambda s: shown(s, False), "Back closes the address keyboard")
    for _ in range(5):
        point = approval_toast(screenshot("toast-before-copy"))
        if point:
            adb("shell", "input", "tap", *map(str, point))
            break
        time.sleep(0.4)
    else:
        raise AssertionError("the approval toast was not visible for copying")
    check_system_clipboard("Plain HTTP requires explicit approval")
    check_host_clipboard(files_tab)
    check_multilingual_room_chat(chat_tab)
    check_light_theme()
    print("Android keyboard, focus, and clipboard checks passed", flush=True)


if __name__ == "__main__":
    try:
        main(sys.argv[1], sys.argv[2])
    except Exception:
        with open("keyboard-smoke.log", "a") as file:
            pid = adb("shell", "pidof", PACKAGE, check=False).decode().strip()
            file.write(f"\n== logcat (pid {pid}) ==\n" + adb(
                "logcat", "-d", "--pid=" + (pid or "0"), "-t", "2000",
                check=False).decode(errors="replace"))
        raise
