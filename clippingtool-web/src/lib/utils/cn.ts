/**
 * cn() — class name utility.
 *
 * Combines clsx (conditional class joining) with tailwind-merge (deduplication
 * of conflicting Tailwind utility classes).
 *
 * Use this instead of raw string concatenation for all Tailwind class merging:
 *
 * ```ts
 * import { cn } from '$lib/utils/cn';
 *
 * // Props override defaults cleanly — no duplicate or conflicting classes
 * cn('px-4 py-2 bg-surface', isActive && 'bg-accent', className)
 * ```
 */

import { clsx, type ClassValue } from "clsx";
import { twMerge } from "tailwind-merge";

export function cn(...inputs: ClassValue[]): string {
  return twMerge(clsx(inputs));
}
