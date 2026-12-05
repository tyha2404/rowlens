#!/usr/bin/env bash
# Start/stop throwaway databases for integration tests and local development.
#
#   eval "$(scripts/test-db.sh up)"   # starts PostgreSQL (TLS on) + MySQL, exports URLs
#   scripts/test-db.sh down
#
# PostgreSQL uses Debian's self-signed "snakeoil" certificate, so sslmode=require
# works while verify-full is expected to fail.
set -euo pipefail

PG=rowlens-test-pg
MY=rowlens-test-mysql
PG_URL="postgres://rowlens:rowlens@localhost:54329/rowlens"
MY_URL="mysql://rowlens:rowlens@localhost:33069/rowlens"

running() { docker ps --format '{{.Names}}' | grep -qx "$1"; }

case "${1:-up}" in
  up)
    if ! running "$PG"; then
      docker run -d -q --rm --name "$PG" -p 54329:5432 \
        -e POSTGRES_USER=rowlens -e POSTGRES_PASSWORD=rowlens -e POSTGRES_DB=rowlens \
        postgres:17 \
        -c ssl=on \
        -c ssl_cert_file=/etc/ssl/certs/ssl-cert-snakeoil.pem \
        -c ssl_key_file=/etc/ssl/private/ssl-cert-snakeoil.key >/dev/null
    fi
    if ! running "$MY"; then
      docker run -d -q --rm --name "$MY" -p 33069:3306 \
        -e MYSQL_ROOT_PASSWORD=root -e MYSQL_DATABASE=rowlens \
        -e MYSQL_USER=rowlens -e MYSQL_PASSWORD=rowlens \
        mysql:8.4 >/dev/null
    fi
    until docker exec "$PG" pg_isready -U rowlens -d rowlens >/dev/null 2>&1; do sleep 0.5; done
    until docker exec "$MY" mysql -urowlens -prowlens -e 'SELECT 1' rowlens >/dev/null 2>&1; do sleep 1; done
    echo "export ROWLENS_TEST_PG_URL=$PG_URL"
    echo "export ROWLENS_TEST_MYSQL_URL=$MY_URL"
    ;;
  down)
    docker rm -f "$PG" "$MY" >/dev/null 2>&1 || true
    echo "stopped"
    ;;
  *) echo "usage: $0 up|down" >&2; exit 1 ;;
esac
