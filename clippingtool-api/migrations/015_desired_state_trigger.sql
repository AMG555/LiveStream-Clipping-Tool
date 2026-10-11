-- Migration 015: Sync desired_state when actual_state changes via webhook
--
-- Problem: When MediaMTX fires runOnReady (encoder connects), the API sets
-- actual_state = 'live'. But if desired_state is still 'stopped' (the default),
-- the reconciler immediately flips actual_state back to 'stopped' on its next
-- 15-second pass, preventing the stream from ever showing as live in the dashboard.
--
-- Fix: A BEFORE UPDATE trigger that keeps desired_state in sync with actual_state
-- whenever actual_state changes:
--   actual_state → 'live'    : set desired_state = 'live'   (encoder connected)
--   actual_state → 'stopped' : set desired_state = 'stopped' (encoder disconnected)
--
-- This is the safest fix because it works regardless of which code path updates
-- actual_state (webhook handler, reconciler, or manual SQL). The Rust handlers
-- (stream_started_handler, stream_stopped_handler) also set desired_state directly
-- for defence-in-depth, but this trigger is the authoritative enforcement.

CREATE OR REPLACE FUNCTION sync_desired_from_actual()
RETURNS TRIGGER AS $$
BEGIN
  IF NEW.actual_state = 'live' THEN
    NEW.desired_state := 'live';
  ELSIF NEW.actual_state = 'stopped' AND OLD.actual_state = 'live' THEN
    NEW.desired_state := 'stopped';
  END IF;
  RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS trg_sync_desired_from_actual ON streams;
CREATE TRIGGER trg_sync_desired_from_actual
  BEFORE UPDATE ON streams
  FOR EACH ROW
  WHEN (OLD.actual_state IS DISTINCT FROM NEW.actual_state)
  EXECUTE FUNCTION sync_desired_from_actual();
