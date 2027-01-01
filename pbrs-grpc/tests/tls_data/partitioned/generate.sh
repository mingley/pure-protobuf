#!/usr/bin/env bash
# Regenerate this directory with openssl 3.0 or later: a CA that splits its
# revocation list by scope, two lists for leaves and one for CA certificates.
# The CA key is thrown away. Never use any of this outside tests.
set -euo pipefail
cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
rm -f ./*.crt ./*.key ./*.crl

openssl ecparam -name prime256v1 -genkey -noout -out "$work/ca.key"
openssl req -x509 -new -key "$work/ca.key" -subj "/CN=partitioned CA" -days 7300 \
    -addext 'keyUsage=critical,keyCertSign,cRLSign' -out ca.crt
openssl ecparam -name prime256v1 -genkey -noout -out leaf.key
openssl req -new -key leaf.key -subj "/CN=leaf" -out "$work/csr"
for leaf in good:0x31 revoked:0x32; do
    printf 'basicConstraints=critical,CA:FALSE\nauthorityKeyIdentifier=keyid\nsubjectAltName=DNS:localhost\n' \
        >"$work/ext"
    openssl x509 -req -in "$work/csr" -CA ca.crt -CAkey "$work/ca.key" -set_serial "${leaf#*:}" \
        -extfile "$work/ext" -days 7300 -out "${leaf%:*}.crt" 2>/dev/null
done

crl() { # output scope thisUpdate [revoked serial]
    : >"$work/index"
    [ -z "${4:-}" ] || printf 'R\t460101000000Z\t260101000000Z\t%s\tunknown\t/CN=revoked\n' "$4" >"$work/index"
    echo 01 >"$work/number"
    cat >"$work/ca.cnf" <<CONF
[ca]
default_ca=x
[x]
database=$work/index
crlnumber=$work/number
default_md=sha256
crl_extensions=e
[e]
authorityKeyIdentifier=keyid
issuingDistributionPoint=critical,@scope
[scope]
fullname=URI:http://crl.example/$1
$2=TRUE
CONF
    openssl ca -gencrl -config "$work/ca.cnf" -keyfile "$work/ca.key" -cert ca.crt \
        -crl_lastupdate "$3" -crl_nextupdate 20451231000000Z -out "$1.crl" 2>/dev/null
}
crl leaves onlyuser 20260201000000Z 32
crl authorities onlyCA 20260301000000Z
# Another list for leaves, issued later.
crl more-leaves onlyuser 20260401000000Z
