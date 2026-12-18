import type { AnchorInstructionName } from '../anchor/client';
import type { WorkspaceWorkRecord } from './demoWorkspace';
import type { ActivityItem, ActivityStatus } from './SolanaWorkspaceContext';

export type WorkSortOrder = 'slot-desc' | 'slot-asc' | 'blockTime-desc' | 'blockTime-asc';

export type ActivityStatusFilter = 'all' | ActivityStatus;

export interface WorkFilterCriteria {
  query: string;
  sortOrder: WorkSortOrder;
}

export interface ActivityFilterCriteria {
  status: ActivityStatusFilter;
  instruction: 'all' | AnchorInstructionName;
}

const FORMULA_INJECTION_PREFIX = /^[=+\-@\t\r]/;
const CSV_NEEDS_QUOTING = /[",\n\r]/;

function compareNullableBlockTime(
  a: WorkspaceWorkRecord,
  b: WorkspaceWorkRecord,
  direction: 'asc' | 'desc',
): number {
  const aTime = a.blockTime;
  const bTime = b.blockTime;

  if (aTime === null && bTime === null) {
    return direction === 'desc' ? b.slot - a.slot : a.slot - b.slot;
  }
  if (aTime === null) return 1;
  if (bTime === null) return -1;

  const diff = direction === 'desc' ? bTime - aTime : aTime - bTime;
  if (diff !== 0) return diff;
  return direction === 'desc' ? b.slot - a.slot : a.slot - b.slot;
}

export function filterAndSortWorks(
  works: ReadonlyArray<WorkspaceWorkRecord>,
  criteria: WorkFilterCriteria,
): WorkspaceWorkRecord[] {
  const normalizedQuery = criteria.query.trim().toLowerCase();

  const filtered =
    normalizedQuery.length === 0
      ? [...works]
      : works.filter((work) => {
          const candidates = [
            work.title ?? '',
            work.metadataUri,
            work.recordHashHex,
            `0x${work.recordHashHex}`,
            work.signature,
          ];
          return candidates.some((field) => field.toLowerCase().includes(normalizedQuery));
        });

  filtered.sort((a, b) => {
    switch (criteria.sortOrder) {
      case 'slot-asc':
        return a.slot - b.slot || a.signature.localeCompare(b.signature);
      case 'slot-desc':
        return b.slot - a.slot || a.signature.localeCompare(b.signature);
      case 'blockTime-asc':
        return compareNullableBlockTime(a, b, 'asc') || a.signature.localeCompare(b.signature);
      case 'blockTime-desc':
        return compareNullableBlockTime(a, b, 'desc') || a.signature.localeCompare(b.signature);
      default:
        return b.slot - a.slot || a.signature.localeCompare(b.signature);
    }
  });

  return filtered;
}

export function filterActivities(
  activities: ReadonlyArray<ActivityItem>,
  criteria: ActivityFilterCriteria,
): ActivityItem[] {
  return activities.filter((item) => {
    if (criteria.status !== 'all' && item.status !== criteria.status) {
      return false;
    }
    if (criteria.instruction !== 'all' && item.instruction !== criteria.instruction) {
      return false;
    }
    return true;
  });
}

export function escapeCsvCell(value: string | number | boolean | null | undefined): string {
  if (value === null || value === undefined) {
    return '';
  }

  const raw = String(value);
  const safe = FORMULA_INJECTION_PREFIX.test(raw) ? `'${raw}` : raw;

  if (CSV_NEEDS_QUOTING.test(safe)) {
    return `"${safe.replaceAll('"', '""')}"`;
  }

  return safe;
}

function serializeCsvRow(
  cells: ReadonlyArray<string | number | boolean | null | undefined>,
): string {
  return cells.map((cell) => escapeCsvCell(cell)).join(',');
}

export function serializeWorksToCsv(works: ReadonlyArray<WorkspaceWorkRecord>): string {
  const header = serializeCsvRow([
    'title',
    'metadataUri',
    'recordHashHex',
    'signature',
    'slot',
    'blockTime',
    'version',
    'authority',
    'royaltyPercent',
    'isDemo',
  ]);

  const rows = works.map((work) =>
    serializeCsvRow([
      work.title ?? '',
      work.metadataUri,
      work.recordHashHex,
      work.signature,
      work.slot,
      work.blockTime,
      work.version,
      work.authority,
      work.royaltyPercent ?? '',
      Boolean(work.isDemo),
    ]),
  );

  return [header, ...rows].join('\r\n');
}

export function serializeWorksToJson(works: ReadonlyArray<WorkspaceWorkRecord>): string {
  const payload = works.map((work) => ({
    title: work.title ?? null,
    metadataUri: work.metadataUri,
    recordHashHex: work.recordHashHex,
    signature: work.signature,
    slot: work.slot,
    blockTime: work.blockTime,
    version: work.version,
    authority: work.authority,
    royaltyPercent: work.royaltyPercent ?? null,
    isDemo: Boolean(work.isDemo),
  }));

  return JSON.stringify(payload, null, 2);
}

export function serializeActivitiesToCsv(activities: ReadonlyArray<ActivityItem>): string {
  const header = serializeCsvRow([
    'id',
    'instruction',
    'status',
    'summary',
    'signature',
    'slot',
    'timestamp',
    'amountLamports',
    'isDemo',
    'errorMessage',
  ]);

  const rows = activities.map((item) =>
    serializeCsvRow([
      item.id,
      item.instruction,
      item.status,
      item.summary,
      item.signature ?? '',
      item.slot ?? '',
      item.timestamp,
      item.amountLamports ?? '',
      Boolean(item.isDemo),
      item.errorMessage ?? '',
    ]),
  );

  return [header, ...rows].join('\r\n');
}

export function serializeActivitiesToJson(activities: ReadonlyArray<ActivityItem>): string {
  const payload = activities.map((item) => ({
    id: item.id,
    instruction: item.instruction,
    status: item.status,
    summary: item.summary,
    signature: item.signature ?? null,
    slot: item.slot ?? null,
    timestamp: item.timestamp,
    amountLamports: item.amountLamports ?? null,
    isDemo: Boolean(item.isDemo),
    errorMessage: item.errorMessage ?? null,
  }));

  return JSON.stringify(payload, null, 2);
}

export function triggerBlobDownload(content: string, filename: string, mimeType: string): void {
  if (typeof document === 'undefined' || typeof URL === 'undefined') {
    return;
  }

  const blob = new Blob([content], { type: mimeType });
  const objectUrl = URL.createObjectURL(blob);
  const anchor = document.createElement('a');
  anchor.href = objectUrl;
  anchor.download = filename;
  anchor.style.display = 'none';

  try {
    document.body.appendChild(anchor);
    anchor.click();
  } finally {
    anchor.remove();
    URL.revokeObjectURL(objectUrl);
  }
}
