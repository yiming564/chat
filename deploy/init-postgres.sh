#!/bin/sh
# The official PostgreSQL entrypoint sources this on the first initialization.
psql --username "$POSTGRES_USER" --dbname "$POSTGRES_DB" -v ON_ERROR_STOP=1 <<'SQL'
\getenv password CHAT_DB_PASSWORD
CREATE ROLE chat WITH LOGIN PASSWORD :'password';
CREATE DATABASE chat OWNER chat;
SQL
