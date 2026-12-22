@echo off
rem Abre el juego con Lite-NVIDIA, con tu partida de siempre.
start "" "%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File "%~dp0motor\jugar.ps1"
