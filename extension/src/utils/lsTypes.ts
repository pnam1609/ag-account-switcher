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
  return typeof val === 'string' ? val : null;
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
