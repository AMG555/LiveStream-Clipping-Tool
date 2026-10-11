# Database migrations

SQLx migrations for `clippingtool-api`.

## Conventions

- Migration files are named: `{version}_{description}.sql`
  - Version: Unix timestamp or sequential integer (e.g. `20250115120000_create_organizations.sql`)
- Every `up` migration should have a corresponding `down` section (or separate `down.sql` file)
- Migrations must be backward compatible: the old API version must work against the migrated schema
  during rolling deployments
- Never modify an existing migration file — always create a new one

## Running migrations

```bash
# Using the API binary (preferred)
./target/release/clippingtool-api migrate

# Using sqlx-cli directly
sqlx migrate run --database-url $DATABASE_URL

# Revert last migration
sqlx migrate revert --database-url $DATABASE_URL
```

## Creating a new migration

```bash
sqlx migrate add create_organizations
# Creates: migrations/{timestamp}_create_organizations.sql
```

## Migration checklist

Before writing a migration:
- [ ] Take a manual database snapshot (see runbooks/RUNBOOK-database-backup-restore.md)
- [ ] Test on staging first
- [ ] Verify the migration is backward compatible
- [ ] Add corresponding ERD update to `clippingtool-docs/architecture/ERD.md`
