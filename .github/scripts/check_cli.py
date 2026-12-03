"""Exercise the release CLI with no terminal or display on the Linux CI runner."""

import json
import os
from pathlib import Path
import signal
import ssl
import subprocess
import sys
import tempfile
from urllib.request import urlopen


def main():
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        sample = root / 'shared' / 'sample.txt'
        sample.parent.mkdir()
        sample.write_bytes(b'hello from the terminal host')
        private = root / 'state'
        with subprocess.Popen(
            [sys.argv[1], '--port', '0', '--bind', '127.0.0.1', '--data-dir', str(private), tmp],
            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, text=True,
            env={k: v for k, v in os.environ.items() if k not in {'DISPLAY', 'WAYLAND_DISPLAY', 'EMWS_PASSWORD'}},
        ) as host:
            try:
                address = host.stdout.readline().strip()
                assert address.startswith('https://127.0.0.1:')
                pem, _ = json.loads((private / 'authority.json').read_text())
                tls = ssl.create_default_context(cadata=pem)
                with urlopen(address + '/api/files', context=tls, timeout=10) as response:
                    assert json.load(response) == [{'name': sample.name, 'size': sample.stat().st_size}]
                with urlopen(address + '/api/download?file=sample.txt', context=tls, timeout=10) as response:
                    assert response.read() == sample.read_bytes()
                host.send_signal(signal.SIGINT)
                assert host.wait(timeout=10) == 0
            finally:
                if host.poll() is None:
                    host.kill()


if __name__ == '__main__':
    main()
