# Security Policy

## Supported Versions

Only the latest published release (`v1.2.x`) receives security fixes.

## Reporting a Vulnerability

Do not open a public GitHub issue for security vulnerabilities.

Report issues privately through GitHub Security Advisories:
https://github.com/Moha279/Tasksteady/security/advisories/new

Include:
- Steps to reproduce or a proof of concept
- The affected version and Windows 11 build
- What data or behavior is at risk

## Scope

Tasksteady is a local, offline Windows 11 desktop app backed by SQLite in `%APPDATA%\Tasksteady\tasksteady.db` with no server or account system. Its only network call is the optional update check: it asks GitHub for the newest version number, once a day if the user agreed, or when the user clicks "Check now". It never downloads or installs anything by itself. Reports affecting the desktop app, installer scripts (`tools/`), GitHub Actions workflows, or published releases are in scope.
