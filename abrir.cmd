@echo off
cd /d "%~dp0"
set "CARGO_TARGET_DIR=%USERPROFILE%\.cargo-target\platify"
cargo build --release --bin app || (pause & exit /b 1)
start "" "%CARGO_TARGET_DIR%\release\app.exe"
