"""Stage the native libraries from each signed standalone APK for Universal."""

import shutil
import sys
import tempfile
from pathlib import Path, PurePosixPath
from zipfile import ZipFile


def extract_libraries(packages, destination, version):
    for abi in ('arm64-v8a', 'armeabi-v7a', 'x86', 'x86_64'):
        stem = f'EMWebShare-Android-{abi}-v{version}'
        # Keep the nested APK seekable without loading it into memory.
        with ZipFile(packages / f'{stem}.zip') as package, tempfile.TemporaryFile() as apk_data:
            with package.open(f'{stem}.apk') as apk_file:
                shutil.copyfileobj(apk_file, apk_data)
            with ZipFile(apk_data) as apk:
                libraries = {}
                for entry in apk.infolist():
                    path = PurePosixPath(entry.filename)
                    if path.parent == PurePosixPath('lib', abi) and path.suffix == '.so':
                        if path.name in libraries:
                            raise ValueError(f'{stem}: duplicate library {path.name}')
                        libraries[path.name] = entry
                if not {'libemwebshare.so', 'libc++_shared.so'} <= libraries.keys():
                    raise ValueError(f'{stem}: missing required native libraries')

                output = destination / abi
                output.mkdir(parents=True, exist_ok=True)
                for name, entry in libraries.items():
                    with apk.open(entry) as source, (output / name).open('wb') as target:
                        shutil.copyfileobj(source, target)
                print(f'{abi}: reused {len(libraries)} libraries from the signed APK')


if __name__ == '__main__':
    packages, destination, version = sys.argv[1:]
    extract_libraries(Path(packages), Path(destination), version)
