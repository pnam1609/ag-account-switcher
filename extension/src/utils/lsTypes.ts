/**
 * Defensive schema decoders for Language Server `userTier` and `planStatus` payloads.
 */

import { isRecord } from '../shared/helpers';

type NullableString = string | null;
type NullableNumber = number | null;

export interface SafeCreditEntry {
  creditType: string;
  creditAmount?: string;
}

export interface SafeUserTier {
  id: NullableString;
  name: NullableString;
  availableCredits: SafeCreditEntry[];
}

export interface SafePlanInfo {
  monthlyFlowCredits: NullableNumber;
  monthlyPromptCredits: NullableNumber;
}

export interface SafePlanStatus {
  availableFlowCredits: NullableNumber;
  availablePromptCredits: NullableNumber;
  planInfo: SafePlanInfo;
}

function readNullableStr(record: Record<string, unknown>, field: string): NullableString {
  const val = record[field];
  return typeof val === 'string' ? val : null;
}

function readNullableNum(record: Record<string, unknown>, field: string): NullableNumber {
  const val = record[field];
  return typeof val === 'number' ? val : null;
}

function decodeCreditEntry(candidate: unknown): SafeCreditEntry | null {
  if (!isRecord(candidate)) return null;
  const creditType = readNullableStr(candidate, 'creditType');
  if (creditType === null) return null;
  const creditAmount = readNullableStr(candidate, 'creditAmount');
  return creditAmount === null ? { creditType } : { creditType, creditAmount };
}

export function parseUserTier(input: unknown): SafeUserTier {
  if (!isRecord(input)) {
    return { id: null, name: null, availableCredits: [] };
  }
  const sourceList = Array.isArray(input.availableCredits) ? input.availableCredits : [];
  const availableCredits = sourceList
    .map(decodeCreditEntry)
    .filter((entry): entry is SafeCreditEntry => entry !== null);

  return {
    id: readNullableStr(input, 'id'),
    name: readNullableStr(input, 'name'),
    availableCredits,
  };
}

export function parsePlanStatus(input: unknown): SafePlanStatus {
  const root = isRecord(input) ? input : {};
  const nested = isRecord(root.planInfo) ? root.planInfo : {};

  return {
    availableFlowCredits: readNullableNum(root, 'availableFlowCredits'),
    availablePromptCredits: readNullableNum(root, 'availablePromptCredits'),
    planInfo: {
      monthlyFlowCredits: readNullableNum(nested, 'monthlyFlowCredits'),
      monthlyPromptCredits: readNullableNum(nested, 'monthlyPromptCredits'),
    },
  };
}
