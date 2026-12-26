#!/usr/bin/env bash
# Start/stop throwaway databases for integration tests and local development.
#
#   eval "$(scripts/test-db.sh up)"       # starts PostgreSQL (TLS on) + MySQL, exports URLs
#   eval "$(scripts/test-db.sh compat)"   # also CockroachDB + TiDB (compatibility tests)
#   eval "$(scripts/test-db.sh mssql)"    # also SQL Server (TDS driver tests)
#   eval "$(scripts/test-db.sh nosql)"    # also MongoDB + Redis (document / key-value driver tests)
#   scripts/test-db.sh down
#
# PostgreSQL uses Debian's self-signed "snakeoil" certificate, so sslmode=require
# works while verify-full is expected to fail.
set -euo pipefail

PG=rowlens-test-pg
MY=rowlens-test-mysql
CRDB=rowlens-test-cockroach
TIDB=rowlens-test-tidb
MSSQL=rowlens-test-mssql
MONGO=rowlens-test-mongo
REDIS=rowlens-test-redis
PG_URL="postgres://rowlens:rowlens@localhost:54329/rowlens"
MY_URL="mysql://rowlens:rowlens@localhost:33069/rowlens"
CRDB_URL="cockroachdb://root@localhost:26258/defaultdb?sslmode=disable"
TIDB_URL="tidb://root@127.0.0.1:4001/test?sslmode=disable"
MONGO_URL="mongodb://rowlens:rowlens@127.0.0.1:27018/rowlens"
REDIS_URL="redis://:rowlens@127.0.0.1:63799/0"
MSSQL_PASSWORD="Rowlens_Pass1"
MSSQL_URL="sqlserver://sa:${MSSQL_PASSWORD}@127.0.0.1:14334/master?sslmode=require"

running() { docker ps --format '{{.Names}}' | grep -qx "$1"; }
# The TiDB image has no client: probe its MySQL port from the host.
mysql_ready() { (exec 3<>/dev/tcp/127.0.0.1/4001) 2>/dev/null; }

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
  compat)
    # Servers that speak the PostgreSQL / MySQL protocol without being them.
    "$0" up
    if ! running "$CRDB"; then
      docker run -d -q --rm --name "$CRDB" -p 26258:26257 \
        cockroachdb/cockroach:v24.3.0 start-single-node --insecure >/dev/null
    fi
    if ! running "$TIDB"; then
      docker run -d -q --rm --name "$TIDB" -p 4001:4000 pingcap/tidb:v8.5.0 >/dev/null
    fi
    until docker exec "$CRDB" ./cockroach sql --insecure -e 'SELECT 1' >/dev/null 2>&1; do sleep 1; done
    until mysql_ready; do sleep 1; done
    echo "export ROWLENS_TEST_COCKROACH_URL=$CRDB_URL"
    echo "export ROWLENS_TEST_TIDB_URL=$TIDB_URL"
    ;;
  down)
    docker rm -f "$PG" "$MY" "$CRDB" "$TIDB" "$MSSQL" "$MONGO" "$REDIS" >/dev/null 2>&1 || true
    echo "stopped"
    ;;
  mssql)
    # SQL Server speaks TDS. The SQL Server 2022 image is amd64-only and does
    # not start under qemu on Apple Silicon, so arm64 hosts use Azure SQL Edge
    # (same protocol, native arm64).
    if ! running "$MSSQL"; then
      case "$(uname -m)" in
        arm64|aarch64) image=mcr.microsoft.com/azure-sql-edge:latest ;;
        *) image=mcr.microsoft.com/mssql/server:2022-latest ;;
      esac
      docker run -d -q --rm --name "$MSSQL" -p 14334:1433 \
        -e ACCEPT_EULA=Y -e "MSSQL_SA_PASSWORD=$MSSQL_PASSWORD" "$image" >/dev/null
    fi
    # Not grep -q: it stops reading early, and pipefail then turns a long log
    # into a failure that never ends.
    until docker logs "$MSSQL" 2>&1 | grep "ready for client connections" >/dev/null; do sleep 1; done
    echo "export ROWLENS_TEST_MSSQL_URL=$MSSQL_URL"
    ;;
  nosql)
    # MongoDB (wire protocol, command documents) and Redis (RESP, commands).
    if ! running "$MONGO"; then
      docker run -d -q --rm --name "$MONGO" -p 27018:27017 \
        -e MONGO_INITDB_ROOT_USERNAME=rowlens -e MONGO_INITDB_ROOT_PASSWORD=rowlens \
        mongo:7 >/dev/null
    fi
    if ! running "$REDIS"; then
      docker run -d -q --rm --name "$REDIS" -p 63799:6379 redis:7 \
        redis-server --requirepass rowlens >/dev/null
    fi
    until docker exec "$MONGO" mongosh -u rowlens -p rowlens --quiet --eval 'db.runCommand({ping:1}).ok' >/dev/null 2>&1; do sleep 1; done
    until docker exec "$REDIS" redis-cli -a rowlens ping 2>/dev/null | grep -q PONG; do sleep 0.5; done
    echo "export ROWLENS_TEST_MONGO_URL=$MONGO_URL"
    echo "export ROWLENS_TEST_REDIS_URL=$REDIS_URL"
    ;;
  *) echo "usage: $0 up|compat|mssql|nosql|down" >&2; exit 1 ;;
esac
