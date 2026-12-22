@echo off
rem Se abre una sola vez: deja las texturas guardadas en el disco rapido y agranda el archivo de apoyo de la memoria. Pregunta antes de cambiar algo.
rem Para volver atras: "Preparar PC.cmd" /deshacer
if /i "%~1"=="/deshacer" ("%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "%~dp0motor\preparar-pc.ps1" -Deshacer) else ("%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "%~dp0motor\preparar-pc.ps1")
