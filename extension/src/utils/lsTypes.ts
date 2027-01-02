/**
 * Defensive schema decoder for Language Server `userTier` payloads.
 */

import { isRecord } from '../shared/helpers';

type NullableString = string | null;

export interface SafeUserTier {
  id: NullableString;
  name: NullableString;
}

function readNullableStr(record: Record<string, unknown>, field: string): NullableString {
  const val = record[field];
  if (typeof val !== 'string') return null;
  const trimmed = val.trim();
  return trimmed.length > 0 ? trimmed : null;
}

export function parseUserTier(input: unknown): SafeUserTier {
  if (!isRecord(input)) {
    return { id: null, name: null };
  }

  return {
    id: readNullableStr(input, 'id'),
    name: readNullableStr(input, 'name'),
  };
}
