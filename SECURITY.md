# Security policy

## Reporting a vulnerability

**Please do not open a public issue for security problems.**

Report privately through GitHub: open the repository's **Security** tab and
choose **Report a vulnerability**. Only the maintainer can see the report.

Please include what you found, how to reproduce it, and the Zurfer version
(or commit). You will get a reply within 7 days. Once a fix is released, the
issue is disclosed in the release notes and credited to you unless you prefer
otherwise.

## Supported versions

Only the latest release receives security fixes. Zurfer has no auto-update:
download new versions from GitHub Releases.

## Scope

In scope: Zurfer's own code (UI, request blocking, URL cleaning, settings,
data wiping), and anything that makes Zurfer keep browsing data on disk or
send data it documents it does not send.

Out of scope: bugs in the WebView2 engine itself; report those to Microsoft
(https://msrc.microsoft.com). Ads or trackers that slip through filter lists
are ordinary bugs, not vulnerabilities: please open a normal issue.
