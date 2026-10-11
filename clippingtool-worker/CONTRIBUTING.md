# Contributing to clippingtool-worker

---

## FFmpeg command rules

**All FFmpeg invocations must use `FfmpegCommand::new()`** from `src/ffmpeg/builder.rs`.

Never construct FFmpeg commands via string interpolation or shell execution:

```rust
// BAD: shell injection risk
std::process::Command::new("sh")
    .arg("-c")
    .arg(format!("ffmpeg -i {} -c copy {}", input, output))
    .spawn();

// GOOD: explicit argv, no shell
FfmpegCommand::new(&cfg.ffmpeg_binary_path)
    .input(input)
    .stream_copy()
    .output(output)
    .build()
    .spawn();
```

Job payload content (user-controlled) must never reach a shell.

---

## Job handler pattern

Every job handler in `src/jobs/` must:

1. Accept the typed job struct from `clippingtool-types`
2. Create a unique temp directory: `{TEMP_DIR}/{job_id}/`
3. Execute work (download → FFmpeg → upload)
4. Report completion or failure to control plane
5. Clean up temp directory (even on error — use `defer`-style cleanup)

```rust
pub async fn handle(job: SomeJob, r2: &Arc<R2Client>, cfg: &Arc<Config>) -> Result<()> {
    let temp_dir = format!("{}/{}", cfg.temp_dir, job.id);
    tokio::fs::create_dir_all(&temp_dir).await?;

    // Ensure cleanup on all exit paths
    let cleanup = scopeguard::defer_on_unwind!(tokio::fs::remove_dir_all(&temp_dir));

    // ... job logic ...

    tokio::fs::remove_dir_all(&temp_dir).await.ok();
    Ok(())
}
```

---

## Error handling

- Never `unwrap()` or `expect()` in production code
- Propagate errors with `?`
- Log FFmpeg stderr on non-zero exit — it contains the actual error
- Dead-letter queue handling: after `max_attempts`, push to `{queue}:dead` and report failure to control plane

---

## Adding a new job type

1. Add the struct to `clippingtool-types` (separate repo)
2. Add a handler file in `src/jobs/{name}.rs`
3. Add to `src/jobs/mod.rs` dispatch match
4. Add the queue to `src/queues/mod.rs` spawn list
5. Update `INTERFACES.md` with the new queue

---

## PR checklist

- [ ] `cargo test` passes
- [ ] `cargo clippy -- -D warnings` clean
- [ ] No FFmpeg commands built via shell interpolation
- [ ] Temp directories cleaned up on all exit paths
- [ ] Job completion/failure reported to control plane
- [ ] `INTERFACES.md` updated if new queues added
