/**
 * Base API client — Supabase Auth backed, Zod-validated.
 *
 * All API calls go through this module. It handles:
 *  - Fetching a fresh Supabase JWT before each request (auto-refreshed by Supabase)
 *  - Injecting the Bearer token into every authenticated request
 *  - Parsing the standard ApiResponse / ApiErrorResponse envelope
 *  - Throwing typed ApiError on non-2xx responses
 *  - Runtime Zod schema validation on every parsed response
 *
 * NEVER call fetch() directly in components or route handlers.
 * NEVER cache the JWT token — always call getToken() per request.
 * NEVER call supabase.from() directly — go through the Rust API.
 * Always use this client.
 */

import { PUBLIC_API_URL } from "$env/static/public";
import { getToken } from "$lib/auth/supabase";
import type { ZodTypeAny, infer as ZodInfer } from "zod";

export class ApiError extends Error {
  constructor(
    public readonly code: string,
    message: string,
    public readonly details?: unknown,
    public readonly status?: number,
  ) {
    super(message);
    this.name = "ApiError";
  }
}

type RequestOptions<TSchema extends ZodTypeAny | undefined = undefined> = {
  method?: "GET" | "POST" | "PATCH" | "DELETE" | "PUT";
  body?: unknown;
  signal?: AbortSignal;
  /** If true, the request is sent without an Authorization header (public endpoints). */
  unauthenticated?: boolean;
  /**
   * Optional Zod schema to validate the response body against at runtime.
   * When provided, a parse failure throws ApiError with code SCHEMA_MISMATCH.
   * When omitted, the response is returned as-is (legacy behaviour, avoid for new calls).
   */
  schema?: TSchema;
};

/**
 * Make an API request.
 *
 * For authenticated requests (default), a fresh Supabase JWT is fetched and
 * injected as a Bearer token. If no session exists, the request is sent
 * without an Authorization header (will receive 401 from the API).
 *
 * When `options.schema` is provided, the JSON body is validated against it.
 * A schema mismatch throws `ApiError` with code `SCHEMA_MISMATCH` so callers
 * can distinguish network errors from contract violations.
 *
 * @throws {ApiError} if the response is not 2xx or schema validation fails
 */
export async function apiRequest<
  TSchema extends ZodTypeAny | undefined = undefined,
  T = TSchema extends ZodTypeAny ? ZodInfer<TSchema> : unknown,
>(path: string, options: RequestOptions<TSchema> = {}): Promise<T> {
  const {
    method = "GET",
    body,
    signal,
    unauthenticated = false,
    schema,
  } = options;

  const headers: Record<string, string> = {
    "Content-Type": "application/json",
    Accept: "application/json",
  };

  if (!unauthenticated) {
    // Always fetch a fresh token — Supabase returns a cached token if still valid,
    // or transparently refreshes it. Zero extra network calls in the common case.
    const token = await getToken();
    if (token) {
      headers["Authorization"] = `Bearer ${token}`;
    }
  }

  const response = await fetch(`${PUBLIC_API_URL}${path}`, {
    method,
    headers,
    body: body !== undefined ? JSON.stringify(body) : undefined,
    signal,
  });

  if (!response.ok) {
    let errorPayload: {
      error: { code: string; message: string; details?: unknown };
    };
    try {
      errorPayload = await response.json();
    } catch {
      throw new ApiError(
        "UNKNOWN_ERROR",
        `HTTP ${response.status}`,
        undefined,
        response.status,
      );
    }
    throw new ApiError(
      errorPayload.error.code,
      errorPayload.error.message,
      errorPayload.error.details,
      response.status,
    );
  }

  // 204 No Content — schema validation is skipped (no body)
  if (response.status === 204) {
    return undefined as T;
  }

  const json: unknown = await response.json();

  if (schema) {
    const result = schema.safeParse(json);
    if (!result.success) {
      // Log the full issue list in development to aid debugging
      if (import.meta.env.DEV) {
        console.error(
          `[API] Schema mismatch on ${method} ${path}:`,
          result.error.flatten(),
        );
      }
      throw new ApiError(
        "SCHEMA_MISMATCH",
        `API response did not match expected shape for ${method} ${path}`,
        result.error.flatten(),
        response.status,
      );
    }
    return result.data as T;
  }

  return json as T;
}

/**
 * Convenience helpers — unvalidated (legacy).
 * Prefer the validated variants in each API module (pass schema: XyzSchema).
 */
export const get_ = <T>(path: string, signal?: AbortSignal) =>
  apiRequest<undefined, T>(path, { method: "GET", signal });

export const post = <T>(path: string, body?: unknown) =>
  apiRequest<undefined, T>(path, { method: "POST", body });

/** Alias for post — trailing underscore avoids reserved-word conflicts */
export const post_ = post;

export const patch = <T>(path: string, body?: unknown) =>
  apiRequest<undefined, T>(path, { method: "PATCH", body });

/** Alias for patch — trailing underscore avoids reserved-word conflicts */
export const patch_ = patch;

export const del = <T>(path: string) =>
  apiRequest<undefined, T>(path, { method: "DELETE" });

/**
 * Validated request helpers — pass a Zod schema, get back an inferred type.
 * These are the preferred helpers for all new code.
 */
export const getV = <S extends ZodTypeAny>(
  path: string,
  schema: S,
  signal?: AbortSignal,
) => apiRequest(path, { method: "GET", signal, schema });

export const postV = <S extends ZodTypeAny>(
  path: string,
  schema: S,
  body?: unknown,
) => apiRequest(path, { method: "POST", body, schema });

export const patchV = <S extends ZodTypeAny>(
  path: string,
  schema: S,
  body?: unknown,
) => apiRequest(path, { method: "PATCH", body, schema });

export const delV = <S extends ZodTypeAny>(path: string, schema: S) =>
  apiRequest(path, { method: "DELETE", schema });
