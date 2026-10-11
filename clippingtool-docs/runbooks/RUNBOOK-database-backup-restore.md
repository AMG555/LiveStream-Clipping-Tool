# Runbook: PostgreSQL backup and restore

---

## Backup strategy

PostgreSQL is managed by **Supabase**. Automated backups are enabled at the provider level:

- **Point-in-time recovery (PITR):** 7-day window (minimum; extend for compliance)
- **Daily snapshots:** Taken by the managed service automatically
- **Manual snapshots:** Taken before schema migrations or major changes

---

## Before any migration — take a manual snapshot

Take a manual pg_dump backup before running any schema migration:

```bash
# Manual pg_dump before migration (always use port 5432, never 6543)
pg_dump \
  --host=$DB_HOST \
  --port=5432 \
  --username=$DB_USER \
  --dbname=clippingtool \
  --format=custom \
  --file=/tmp/pre-migration-$(date +%Y%m%d%H%M%S).pgdump

# Upload to R2 for safekeeping
aws s3 cp /tmp/pre-migration-*.pgdump \
  s3://clippingtool-backups/postgres/ \
  --endpoint-url https://$R2_ACCOUNT_ID.r2.cloudflarestorage.com

rm /tmp/pre-migration-*.pgdump
```

For PITR snapshots, use the **Supabase dashboard → Database → Backups** before any significant change.

---

## Verify automated backups are enabled

Go to **Supabase Dashboard → Project → Database → Backups** and confirm:
- PITR is enabled (Pro plan or above)
- Retention window shows ≥ 7 days
- Last backup timestamp is recent

---

## Manual backup (pg_dump to S3/R2)

For an additional off-provider backup:

```bash
# On any server with psql access
pg_dump \
  --host=$DB_HOST \
  --username=$DB_USER \
  --dbname=clippingtool \
  --format=custom \
  --file=/tmp/clippingtool-$(date +%Y%m%d%H%M%S).pgdump

# Upload to R2
aws s3 cp /tmp/clippingtool-*.pgdump \
  s3://clippingtool-backups/postgres/ \
  --endpoint-url https://$R2_ACCOUNT_ID.r2.cloudflarestorage.com

# Remove local file
rm /tmp/clippingtool-*.pgdump
```

---

## Restore from point-in-time (PITR)

**Use for:** Data corruption, accidental DELETE without WHERE, migration gone wrong.

1. Go to **Supabase Dashboard → Database → Backups → Point in Time Recovery**
2. Select the target timestamp (before the incident)
3. Supabase restores to a new database instance
4. Verify data integrity using the row-count checks below
5. Update `DATABASE_URL` in API `.env` to the restored instance and restart API instances

**Do not remove the original instance until the restore is verified.**

---

## Restore from daily snapshot

1. Go to **Supabase Dashboard → Database → Backups → Daily Backups**
2. Select the snapshot to restore from
3. Supabase restores to a new database instance
4. Verify and cut over as above

---

## Restore from pg_dump file

```bash
# Restore to an empty target database
pg_restore \
  --host=$DB_HOST \
  --username=$DB_USER \
  --dbname=clippingtool_restored \
  --clean \
  --if-exists \
  /path/to/backup.pgdump
```

---

## Verify restore integrity

After any restore, run:

```bash
# Row counts on critical tables
psql $DATABASE_URL -c "
  SELECT 'organizations' AS t, count(*) FROM organizations
  UNION ALL SELECT 'users', count(*) FROM users
  UNION ALL SELECT 'streams', count(*) FROM streams
  UNION ALL SELECT 'clips', count(*) FROM clips
  UNION ALL SELECT 'recording_segments', count(*) FROM recording_segments;
"
```

Compare counts against pre-incident metrics.

---

## RTO / RPO targets

| Metric | Target |
|---|---|
| Recovery Point Objective (RPO) | ≤ 5 minutes (PITR) |
| Recovery Time Objective (RTO) | ≤ 30 minutes for restore + verification |

---

## See also

- [Incident response](RUNBOOK-incident-response.md)
- [Deploy API](RUNBOOK-deploy-api.md) — always backup before migrations
