@echo off
rem Starts Rust Vault and opens it in your browser. Close this window to stop it.
rem Your notes live in Documents\Rust Vault (or the folder in RUST_VAULT_DIR).
setlocal
if "%RUST_VAULT_DIR%"=="" (set "VAULT=%USERPROFILE%\Documents\Rust Vault") else (set "VAULT=%RUST_VAULT_DIR%")
if not exist "%VAULT%" (
  mkdir "%VAULT%"
  "%~dp0rust-vault.exe" --vault "%VAULT%" init
)
title Rust Vault
"%~dp0rust-vault.exe" --vault "%VAULT%" web --open
if errorlevel 1 pause
