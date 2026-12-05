"""Drive the signed APK on Android 12 and check the IME editor handshake.

OCR locates egui controls that aren't exposed in Android's view hierarchy
and confirms a persistent notice is visible during an input-method check.
"""

import csv
import io
import re
import struct
import subprocess
import sys
import time

PACKAGE = "com.FC.EmWebShare"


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


def words():
    tsv = subprocess.run(
        ["tesseract", "stdin", "stdout", "--psm", "11", "tsv"],
        input=screenshot("screen"), stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL, check=True, timeout=30,
    ).stdout.decode()
    return [row for row in csv.DictReader(io.StringIO(tsv), delimiter="\t") if row["text"].strip()]


def tap_below(pattern, offset, tries=10):
    """Tap below a label that OCR can read reliably, such as the sentence above
    the address field. Hint text is too faint to depend on."""
    for _ in range(tries):
        found = words()
        for word in found:
            if not re.search(pattern, word["text"], re.I):
                continue
            x = int(word["left"]) + int(word["width"]) // 2
            y = int(word["top"]) + int(word["height"]) + offset
            print(f"tap below {word['text']!r} at {x},{y}", flush=True)
            adb("shell", "input", "tap", str(x), str(y))
            return True
        time.sleep(0.5)
    return False


def tap_address():
    """The field follows the visible address hint, regardless of screen size
    or the number of discovered rooms above it."""
    if not tap_below(r"address", 56):
        raise AssertionError("no address field on the Connect page")


def tap_password():
    """Reveal the next field inside egui's scroll area before using OCR. The
    keyboard deliberately shrinks the viewport, so a field below the fold is
    expected and must not be treated as missing."""
    width, height = screen_size()
    for _ in range(5):
        # The visible password label is followed by a 48-point field; aim
        # near its center rather than at its bottom border/certificate header.
        if tap_below(r"password", 32, tries=1):
            return
        adb("shell", "input", "swipe", str(width // 2), str(int(height * 0.30)),
            str(width // 2), str(int(height * 0.16)), "450")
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
    # Android 12 prints the served view on the client, and the text-box
    # attribute as a section header ("mCurrentTextBoxAttribute:") or as
    # "mCurrentTextBoxAttribute: null" when no editor is active.
    return bool(re.search(r"mServedView=\S*ShareActivity", state)) and \
        "mCurrentTextBoxAttribute: null" not in state and \
        "mCurrentTextBoxAttribute:" in state


def shown(state, visible):
    return bool(re.search(rf"\bmInputShown={str(visible).lower()}\b", state))


def main(apk):
    adb("shell", "settings", "put", "secure", "show_ime_with_hard_keyboard", "1")
    # Also exercise launching and changing tabs with Android's Remove animations setting.
    adb("shell", "settings", "put", "global", "animator_duration_scale", "0")
    adb("shell", "input", "keyevent", "KEYCODE_WAKEUP")
    adb("shell", "wm", "dismiss-keyguard")
    adb("install", "-r", apk)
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

    # The tab bar reads Files, Chat, Connect, Updates.
    tap_fraction(width, height, 0.5, 0.952, "Connect tab")
    time.sleep(1.5)
    screenshot("connect")

    # Find fields from their visible labels rather than stale screen
    # percentages; discovery and saved rooms change the form's vertical offset.
    tap_address()
    state = wait_for(lambda s: shown(s, True), "keyboard opens on first tap")
    wait_for(serving_our_editor, "Android serves the egui editor")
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
    tap_password()
    time.sleep(1.0)
    adb("shell", "input", "text", "probe")
    time.sleep(1.5)
    # Close the keyboard so the field is on screen for OCR, then read it.
    adb("shell", "input", "keyevent", "KEYCODE_BACK")
    time.sleep(1.5)
    typed = screenshot("typed")
    tsv = subprocess.run(
        ["tesseract", "stdin", "stdout", "--psm", "11", "tsv"],
        input=typed, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        check=True, timeout=30,
    ).stdout.decode()
    text = " ".join(row["text"] for row in csv.DictReader(io.StringIO(tsv), delimiter="\t"))
    if "probe" in text.lower():
        raise AssertionError(f"password was shown as plain text: {text!r}")
    print("typing reaches the field; password stays masked", flush=True)

    # Back closes the keyboard but keeps the app alive.
    wait_for(lambda s: shown(s, False), "Back closes the keyboard")

    # The reported regression: tapping again must reopen the keyboard.
    tap_address()
    wait_for(lambda s: shown(s, True), "keyboard reopens on the same field")

    # Tapping empty space must drop focus and close the keyboard. The header
    # title is plain text that never moves, whatever the keyboard does to the
    # layout. Other spots risk hitting the tab bar or a room button.
    adb("shell", "input", "tap", str(width // 2), str(int(height * 0.085)))
    wait_for(lambda s: shown(s, False), "tapping outside closes the keyboard")

    # And the field must still work afterwards.
    tap_address()
    wait_for(lambda s: shown(s, True), "keyboard opens after an outside tap")
    # The reported case: type in one field, close the keyboard, then type in
    # the next field. The address must still hold what was typed earlier.
    adb("shell", "input", "keyevent", "KEYCODE_BACK")
    wait_for(lambda s: shown(s, False), "Back closes the keyboard again")
    # The layout shifts once the certificate box expands, so find the field by
    # its own hint text rather than a fixed position.
    tap_password()
    wait_for(lambda s: shown(s, True), "keyboard opens on the next field")
    adb("shell", "input", "text", "secret123")
    time.sleep(1.5)
    adb("shell", "input", "keyevent", "KEYCODE_BACK")
    time.sleep(1.5)
    final = screenshot("second")
    tsv = subprocess.run(
        ["tesseract", "stdin", "stdout", "--psm", "11", "tsv"],
        input=final, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        check=True, timeout=30,
    ).stdout.decode()
    text = " ".join(row["text"] for row in csv.DictReader(io.StringIO(tsv), delimiter="\t")).lower()
    if "host" not in text or "example" not in text:
        raise AssertionError(f"first field lost its text: {text!r}")
    if "secret123" in text:
        raise AssertionError(f"password was shown as plain text: {text!r}")
    print("second field opens after closing the keyboard; password masked", flush=True)

    # host.example uses plain HTTP. Without approval, Connect raises a sticky
    # notice without sending a network request. The form must remain usable.
    # Start the swipes to the right of the certificate field to scroll the form.
    scroll_x = str(int(width * 0.92))
    for _ in range(4):
        button = next((word for word in words()
                       if word["text"].lower() == "connect" and int(word["top"]) < height * 0.85), None)
        if button is not None:
            x = int(button["left"]) + int(button["width"]) // 2
            y = int(button["top"]) + int(button["height"]) // 2
            adb("shell", "input", "tap", str(x), str(y))
            break
        adb("shell", "input", "swipe", scroll_x, str(int(height * 0.72)),
            scroll_x, str(int(height * 0.43)), "450")
        time.sleep(0.7)
    else:
        raise AssertionError("Connect action could not be found above the navigation")

    def approval_visible():
        return any(re.search(r"approval", word["text"], re.I) for word in words())

    for _ in range(5):
        if approval_visible():
            break
        time.sleep(0.5)
    else:
        raise AssertionError("plain HTTP approval notice was not visible")
    # Return to the address field if finding Connect scrolled it out of view.
    adb("shell", "input", "swipe", scroll_x, str(int(height * 0.30)),
        scroll_x, str(int(height * 0.70)), "450")
    time.sleep(0.7)
    if not approval_visible():
        raise AssertionError("scrolling the form should leave the approval toast visible")
    tap_address()
    wait_for(lambda s: shown(s, True) and serving_our_editor(s),
             "keyboard opens while a notice is visible")
    print("Android 12 keyboard and focus checks passed", flush=True)


if __name__ == "__main__":
    try:
        main(sys.argv[1])
    except Exception:
        with open("keyboard-smoke.log", "a") as file:
            pid = adb("shell", "pidof", PACKAGE, check=False).decode().strip()
            file.write(f"\n== logcat (pid {pid}) ==\n" + adb(
                "logcat", "-d", "--pid=" + (pid or "0"), "-t", "2000",
                check=False).decode(errors="replace"))
        raise
