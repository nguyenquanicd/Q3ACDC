#!/usr/bin/env bash
# Sign one Windows binary with a code-signing certificate from the current
# user's certificate store (no .pfx file, no password on disk).
#
#   Q3ACDC_CERT_SHA1=<thumbprint> \
#   Q3ACDC_SIGN_CMD="bash packaging/sign-windows.sh" packaging/package.sh
#
# Q3ACDC_CERT_SHA1   thumbprint of the certificate in Cert:\CurrentUser\My
# Q3ACDC_TIMESTAMP   optional RFC 3161 timestamp server URL (none by default)
# Q3ACDC_SIGNTOOL    optional path to signtool.exe (else the newest x64
#                    signtool of the Windows 10/11 SDK)
set -euo pipefail
file="${1:?usage: sign-windows.sh <file>}"
thumb="${Q3ACDC_CERT_SHA1:?set Q3ACDC_CERT_SHA1 to the certificate thumbprint}"
tool="${Q3ACDC_SIGNTOOL:-}"
if [ -z "$tool" ]; then
    tool=$(ls -1 "/c/Program Files (x86)/Windows Kits/10/bin/"*/x64/signtool.exe 2>/dev/null | sort | tail -1)
fi
[ -n "$tool" ] && [ -x "$tool" ] || { echo "signtool.exe not found (install the Windows SDK or set Q3ACDC_SIGNTOOL)" >&2; exit 1; }
args=(sign //sha1 "$thumb" //s My //fd sha256)
if [ -n "${Q3ACDC_TIMESTAMP:-}" ]; then
    args+=(//tr "$Q3ACDC_TIMESTAMP" //td sha256)
fi
"$tool" "${args[@]}" "$file"
