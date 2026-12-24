#!/bin/sh
# Run from the repository root. Never replace a live stack's credentials.
set -eu
umask 077
set -C
admin=$(openssl rand -hex 32)
database=$(openssl rand -hex 32)
valkey=$(openssl rand -hex 32)
{
    printf 'CHAT_PG_ADMIN_PASSWORD=%s\n' "$admin"
    printf 'CHAT_DB_PASSWORD=%s\n' "$database"
    printf 'CHAT_KV_PASSWORD=%s\n' "$valkey"
} > "${1:-.env}"
