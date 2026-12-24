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
    cat <<'ENV'

# Set either URL to skip that container. See docs/deploy.md before moving data.
# CHAT_DATABASE_URL='postgres://chat:REPLACE_PASSWORD@127.0.0.1:5432/chat?sslmode=disable'
# CHAT_VALKEY_URL='redis://:REPLACE_PASSWORD@127.0.0.1:6379/0'
ENV
} > "${1:-.env}"
