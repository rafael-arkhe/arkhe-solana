import type { To } from 'react-router-dom';
import { buildUrlWithWorkspaceMode } from '../solana/demoWorkspace';
import { useSolanaWorkspace } from '../solana/SolanaWorkspaceContext';

function formatToHref(to: To): string {
  if (typeof to === 'string') {
    return to;
  }
  const pathname = to.pathname ?? '';
  const search = to.search ? (to.search.startsWith('?') ? to.search : `?${to.search}`) : '';
  const hash = to.hash ? (to.hash.startsWith('#') ? to.hash : `#${to.hash}`) : '';
  return `${pathname}${search}${hash}`;
}

export function useWorkspaceHref(to: To): string {
  const { mode } = useSolanaWorkspace();
  const effectiveMode = mode === 'demo' ? 'demo' : 'live';
  return buildUrlWithWorkspaceMode(formatToHref(to), effectiveMode);
}
