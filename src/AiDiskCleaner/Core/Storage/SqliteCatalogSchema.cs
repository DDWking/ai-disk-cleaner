using System.IO;
using Microsoft.Data.Sqlite;

namespace AiDiskCleaner.Core.Storage;

/// <summary>
/// Persistent SQLite (WAL) catalog for volume summaries, persistent Keep policy memory,
/// quarantine vault ledger, and execution audit logs.
/// </summary>
public sealed class SqliteCatalogStore
{
    public const int CurrentSchemaVersion = 4;

    private readonly string _connectionString;
    internal string KeepLockPath { get; }

    public SqliteCatalogStore(string databasePath)
    {
        if (string.IsNullOrWhiteSpace(databasePath))
        {
            throw new ArgumentException("Database path must be non-empty.", nameof(databasePath));
        }

        databasePath = Path.GetFullPath(databasePath);
        KeepLockPath = databasePath + ".keep-lock";
        var directory = Path.GetDirectoryName(databasePath);
        if (!string.IsNullOrWhiteSpace(directory))
        {
            Directory.CreateDirectory(directory);
        }

        var builder = new SqliteConnectionStringBuilder
        {
            DataSource = databasePath,
            Mode = SqliteOpenMode.ReadWriteCreate,
            Cache = SqliteCacheMode.Shared,
            Pooling = true,
        };
        _connectionString = builder.ToString();
    }

    public SqliteConnection OpenConnection()
    {
        var conn = new SqliteConnection(_connectionString);
        try
        {
            conn.Open();
            using var pragma = conn.CreateCommand();
            pragma.CommandText = """
                PRAGMA journal_mode = WAL;
                PRAGMA synchronous = NORMAL;
                PRAGMA foreign_keys = ON;
                PRAGMA busy_timeout = 5000;
                """;
            pragma.ExecuteNonQuery();
            return conn;
        }
        catch
        {
            conn.Dispose();
            throw;
        }
    }

    public void InitializeSchema()
    {
        using var conn = OpenConnection();
        using var tx = conn.BeginTransaction();
        using var cmd = conn.CreateCommand();
        cmd.Transaction = tx;
        cmd.CommandText = """
            DROP TABLE IF EXISTS entity_members;
            DROP TABLE IF EXISTS dependency_edges;
            DROP TABLE IF EXISTS entities;
            DROP TABLE IF EXISTS anchors;
            DROP TABLE IF EXISTS nodes;
            DROP TABLE IF EXISTS schema_meta;

            CREATE TABLE IF NOT EXISTS volumes (
                vol_serial TEXT PRIMARY KEY,
                drive_letter TEXT NOT NULL,
                fs_type TEXT NOT NULL,
                total_capacity_bytes INTEGER NOT NULL,
                total_used_bytes INTEGER NOT NULL,
                free_bytes INTEGER NOT NULL,
                deduped_mft_allocated_bytes INTEGER NOT NULL,
                system_reserved_bytes INTEGER NOT NULL,
                quarantine_pending_bytes INTEGER NOT NULL DEFAULT 0,
                unindexed_gap_bytes INTEGER NOT NULL DEFAULT 0,
                hardlink_inflation_saved_bytes INTEGER NOT NULL DEFAULT 0,
                cloud_placeholder_logical_bytes INTEGER NOT NULL DEFAULT 0,
                usn_journal_id INTEGER NOT NULL DEFAULT 0,
                last_usn INTEGER NOT NULL DEFAULT 0,
                scanned_at_utc TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS user_decisions (
                path_hash TEXT PRIMARY KEY,
                canonical_path TEXT NOT NULL,
                decision TEXT NOT NULL,
                note TEXT,
                fingerprint TEXT,
                updated_at_utc TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS quarantine_ledger (
                txn_id TEXT NOT NULL,
                item_hash TEXT NOT NULL,
                vol_serial TEXT NOT NULL,
                original_path TEXT NOT NULL,
                quarantine_path TEXT NOT NULL,
                allocated_bytes INTEGER NOT NULL,
                action_kind TEXT NOT NULL,
                review_signature TEXT NOT NULL,
                quarantined_at_utc TEXT NOT NULL,
                expires_at_utc TEXT NOT NULL,
                state TEXT NOT NULL,
                PRIMARY KEY (txn_id, item_hash)
            );

            CREATE TABLE IF NOT EXISTS audit_log (
                audit_id INTEGER PRIMARY KEY AUTOINCREMENT,
                txn_id TEXT NOT NULL,
                scan_id TEXT NOT NULL,
                action_kind TEXT NOT NULL,
                canonical_path TEXT NOT NULL,
                estimated_bytes INTEGER NOT NULL,
                measured_delta_bytes INTEGER,
                disposition TEXT NOT NULL,
                review_signature TEXT NOT NULL,
                executed_at_utc TEXT NOT NULL
            );
            """;
        cmd.ExecuteNonQuery();

        // Optional v4 ledger metadata is detected by column presence, preserving existing v4 readers.
        using (var columns = conn.CreateCommand())
        {
            columns.Transaction = tx;
            columns.CommandText = "SELECT COUNT(*) FROM pragma_table_info('quarantine_ledger') WHERE name = 'target_identity';";
            if (Convert.ToInt32(columns.ExecuteScalar()) == 0)
            {
                using var migration = conn.CreateCommand();
                migration.Transaction = tx;
                migration.CommandText = "ALTER TABLE quarantine_ledger ADD COLUMN target_identity TEXT;";
                migration.ExecuteNonQuery();
            }
        }

        using var ver = conn.CreateCommand();
        ver.Transaction = tx;
        ver.CommandText = $"PRAGMA user_version = {CurrentSchemaVersion};";
        ver.ExecuteNonQuery();
        tx.Commit();
    }

    public static void ClearConnectionPools() => SqliteConnection.ClearAllPools();
}
