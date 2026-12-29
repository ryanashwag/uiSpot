@echo off
rem Double-click to build and open the newest version.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\try.ps1"
if errorlevel 1 pause
