#!/usr/bin/env bash
# Regenerate the test certificates in this directory with openssl 3.0 or later.
# The CA keys are thrown away. Never use any of this outside tests.
set -euo pipefail
cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
rm -f ./*.crt ./*.key ./*.crl

key() { openssl ecparam -name prime256v1 -genkey -noout -out "$1"; }
sign() { # output issuer serial extensions
    local out=$1 issuer=$2 serial=$3 extensions=$4
    printf 'basicConstraints=critical,CA:FALSE\nauthorityKeyIdentifier=keyid\n%b' \
        "$extensions" >"$work/ext"
    openssl req -new -key "${KEY:-leaf.key}" -subj "/CN=$out" -out "$work/csr"
    openssl x509 -req -in "$work/csr" -CA "$work/$issuer.crt" -CAkey "$work/$issuer.key" \
        -set_serial "$serial" -extfile "$work/ext" -days 7300 -out "$out.crt" 2>/dev/null
}
ca_ext='basicConstraints=critical,CA:TRUE\nkeyUsage=critical,keyCertSign,cRLSign\nsubjectKeyIdentifier=hash\n'
root() { # name subject
    key "$work/$1.key"
    printf "$ca_ext" >"$work/ext"
    openssl req -new -key "$work/$1.key" -subj "/CN=$2" -out "$work/csr"
    openssl x509 -req -in "$work/csr" -key "$work/$1.key" -extfile "$work/ext" \
        -days 7300 -out "$work/$1.crt" 2>/dev/null
}
crl() { # output issuer number thisUpdate nextUpdate [revoked serial]
    : >"$work/index"
    [ -z "${6:-}" ] || printf 'R\t460101000000Z\t260101000000Z\t%s\tunknown\t/CN=revoked\n' "$6" >"$work/index"
    echo "$3" >"$work/number"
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
CONF
    openssl ca -gencrl -config "$work/ca.cnf" -keyfile "$work/$2.key" -cert "$work/$2.crt" \
        -crl_lastupdate "$4" -crl_nextupdate "$5" -out "$1.crl" 2>/dev/null
}

root a "a.example CA"
root b "b.example CA"
# Has the name of the CA of a.example, but another key.
root impostor "a.example CA"
cp "$work/a.crt" ca-a.crt
cp "$work/b.crt" ca-b.crt

key leaf.key
key rotated.key
dns='DNS:localhost'
sign app-a a 0x11 "subjectAltName=$dns,URI:spiffe://a.example/app\n"
KEY=rotated.key sign rotated-a a 0x12 "subjectAltName=$dns,URI:spiffe://a.example/app\n"
sign app-b b 0x13 "subjectAltName=$dns,URI:spiffe://b.example/app\n"
sign forged-a b 0x14 "subjectAltName=$dns,URI:spiffe://a.example/app\n"
sign two-ids a 0x15 "subjectAltName=$dns,URI:spiffe://a.example/app,URI:spiffe://b.example/app\n"
sign no-id a 0x16 "subjectAltName=$dns\n"
sign other-uri a 0x17 "subjectAltName=$dns,URI:https://a.example/app\n"
sign no-dns a 0x18 "subjectAltName=URI:spiffe://a.example/app\n"

# Only "openssl ca" can set both dates.
printf 'basicConstraints=critical,CA:FALSE\nauthorityKeyIdentifier=keyid\n%b' \
    "subjectAltName=$dns,URI:spiffe://a.example/app\n" >"$work/ext"
openssl req -new -key leaf.key -subj "/CN=expired" -out "$work/csr"
: >"$work/issued"
echo 19 >"$work/serial"
cat >"$work/issue.cnf" <<CONF
[ca]
default_ca=x
[x]
database=$work/issued
new_certs_dir=$work
serial=$work/serial
default_md=sha256
policy=p
[p]
commonName=supplied
CONF
openssl ca -batch -notext -config "$work/issue.cnf" -keyfile "$work/a.key" \
    -cert "$work/a.crt" -in "$work/csr" -extfile "$work/ext" -startdate 20200101000000Z \
    -enddate 20210101000000Z -out expired.crt 2>/dev/null

# An intermediate below a, and a leaf below it. The file holds both.
key "$work/middle.key"
printf "$ca_ext"'authorityKeyIdentifier=keyid\n' >"$work/ext"
openssl req -new -key "$work/middle.key" -subj "/CN=a.example intermediate" -out "$work/csr"
openssl x509 -req -in "$work/csr" -CA "$work/a.crt" -CAkey "$work/a.key" -set_serial 0x21 \
    -extfile "$work/ext" -days 7300 -out "$work/middle.crt" 2>/dev/null
sign below-middle middle 0x23 "subjectAltName=$dns,URI:spiffe://a.example/app\n"
cat "$work/middle.crt" >>below-middle.crt

far=20451231000000Z
crl a-none a 01 20260101000000Z "$far"
crl a-revokes-app a 02 20260201000000Z "$far" 11
crl a-revokes-middle a 03 20260201000000Z "$far" 21
crl a-expired a 04 20200101000000Z 20210101000000Z 12
crl a-impostor impostor 05 20260101000000Z "$far"
crl b-none b 01 20260101000000Z "$far"
crl middle-none middle 01 20260101000000Z "$far"
