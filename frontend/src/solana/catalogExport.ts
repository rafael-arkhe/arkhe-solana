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

export function filterAndSortWorks(
  works: ReadonlyArray<WorkspaceWorkRecord>,
  _criteria: WorkFilterCriteria,
): WorkspaceWorkRecord[] {
  return [...works];
}

export function filterActivities(
  activities: ReadonlyArray<ActivityItem>,
  _criteria: ActivityFilterCriteria,
): ActivityItem[] {
  return [...activities];
}

export function escapeCsvCell(value: string | number | boolean | null | undefined): string {
  if (value === null || value === undefined) {
    return '';
  }
  return String(value);
}

export function serializeWorksToCsv(_works: ReadonlyArray<WorkspaceWorkRecord>): string {
  return '';
}

export function serializeWorksToJson(_works: ReadonlyArray<WorkspaceWorkRecord>): string {
  return '[]';
}

export function serializeActivitiesToCsv(_activities: ReadonlyArray<ActivityItem>): string {
  return '';
}

export function serializeActivitiesToJson(_activities: ReadonlyArray<ActivityItem>): string {
  return '[]';
}

export function triggerBlobDownload(_content: string, _filename: string, _mimeType: string): void {
  // Implemented in Commit 2
}
