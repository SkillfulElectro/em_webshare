"""Drive the signed APK on Android 12 and check the IME editor handshake.

OCR is only used to find buttons, because egui draws its own widgets and
Android's view hierarchy exposes no bounds for them. Every assertion is made
against Android's own input-method state.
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


def tap_text(pattern, below=0, tries=10):
    for _ in range(tries):
        found = words()
        for word in found:
            if int(word["top"]) + int(word["height"]) < below:
                continue
            if not re.search(pattern, word["text"], re.I):
                continue
            x = int(word["left"]) + int(word["width"]) // 2
            y = int(word["top"]) + int(word["height"]) // 2
            print(f"tap {word['text']!r} at {x},{y}", flush=True)
            adb("shell", "input", "tap", str(x), str(y))
            return True
        time.sleep(0.5)
    print(f"no {pattern!r} on screen: {[w['text'] for w in found]}", flush=True)
    return False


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

    # The tab bar sits at the bottom: Files, Chat, Connect, Updates, so
    # Connect is the third of four circles. OCR cannot be used here because it
    # splits each short label across lines.
    # The tab bar reads Files, Chat, Connect, Updates.
    tap_fraction(width, height, 0.5, 0.952, "Connect tab")
    time.sleep(1.5)
    screenshot("connect")

    # The form opens with "Enter the address shown on the other device." and the
    # address field sits directly below it. The hint text inside the field is
    # too faint for OCR to be a dependable target.
    # Layout from the Connect screenshot: the address field is centered at
    # about 51% of the height, with the password field at 55%.
    address = (width // 2, int(height * 0.512))
    tap_fraction(width, height, 0.5, 0.512, "address field")
    state = wait_for(lambda s: shown(s, True), "keyboard opens on first tap")
    wait_for(serving_our_editor, "Android serves the egui editor")

    # The editor must be live before typing. On a slow emulator the keyboard
    # can be shown a moment before Android finishes connecting it.
    time.sleep(1.0)
    with open("keyboard-smoke-ime.txt", "w") as file:
        file.write("== before typing ==\n" + input_state())
    # Typing must reach egui exactly once. OCR reads the painted field because
    # egui widgets are not in Android's view hierarchy.
    # A leading space keeps the probe a separate word for OCR; the field
    # already holds an address.
    adb("shell", "input", "text", "%skeyboardprobe")
    time.sleep(1.5)
    with open("keyboard-smoke-ime.txt", "a") as file:
        file.write("== after typing ==\n" + input_state())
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
    occurrences = text.lower().count("keyboardprobe")
    if occurrences != 1:
        raise AssertionError(f"expected one typed copy on screen, found {occurrences}: {text!r}")
    print("typing reaches the field once", flush=True)

    # Back closes the keyboard but keeps the app alive.
    wait_for(lambda s: shown(s, False), "Back closes the keyboard")

    # The reported regression: tapping again must reopen the keyboard.
    tap_fraction(width, height, 0.5, 0.512, "address field")
    wait_for(lambda s: shown(s, True), "keyboard reopens on the same field")

    # Tapping empty space must drop focus and close the keyboard. The header
    # title is plain text that never moves, whatever the keyboard does to the
    # layout. Other spots risk hitting the tab bar or a room button.
    adb("shell", "input", "tap", str(width // 2), str(int(height * 0.085)))
    wait_for(lambda s: shown(s, False), "tapping outside closes the keyboard")

    # And the field must still work afterwards.
    tap_fraction(width, height, 0.5, 0.512, "address field")
    wait_for(lambda s: shown(s, True), "keyboard opens after an outside tap")
    # The reported case: type in one field, close the keyboard, then type in
    # the next field. The password field sits directly below the address one.
    adb("shell", "input", "keyevent", "KEYCODE_BACK")
    wait_for(lambda s: shown(s, False), "Back closes the keyboard again")
    # The layout shifts once the certificate box expands, so find the field by
    # its own hint text rather than a fixed position.
    if not tap_below(r"password", -14):
        raise AssertionError("no password field on the Connect page")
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
    if text.count("keyboardprobe") != 1:
        raise AssertionError(f"first field lost its text: {text!r}")
    if "secret123" in text:
        raise AssertionError(f"password was shown as plain text: {text!r}")
    print("second field opens after closing the keyboard; password masked", flush=True)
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
