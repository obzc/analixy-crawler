#!/bin/sh
# Cross-builds dist/AnalixyCrawler-<version>-windows-x64-setup.exe and a portable zip.
# Needs: mingw-w64, makensis, rustup target x86_64-pc-windows-gnu. The output is unsigned.
set -eu
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc \
    cargo build --release --locked --target x86_64-pc-windows-gnu
mkdir -p dist
python3 packaging/licenses.py
EXE=target/x86_64-pc-windows-gnu/release/analixy-crawler.exe
makensis -V2 -DVERSION="$VERSION" -DEXE="$PWD/$EXE" -DICON="$PWD/packaging/icon.ico" \
    -DLICENSE="$PWD/LICENSE" -DNOTICES="$PWD/target/THIRD_PARTY_LICENSES.txt" \
    -DOUT="$PWD/dist/AnalixyCrawler-$VERSION-windows-x64-setup.exe" packaging/installer.nsi
rm -f "dist/AnalixyCrawler-$VERSION-windows-x64-portable.zip"
zip -j -q "dist/AnalixyCrawler-$VERSION-windows-x64-portable.zip" "$EXE" LICENSE target/THIRD_PARTY_LICENSES.txt
echo "Created Windows installer and portable zip in dist/"
