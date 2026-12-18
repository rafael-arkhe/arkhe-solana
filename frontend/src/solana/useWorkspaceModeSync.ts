import { useCallback, useEffect, useRef, useState } from 'react';
import type { Location, NavigateFunction } from 'react-router-dom';
import {
  buildUrlWithWorkspaceMode,
  parseExplicitWorkspaceModeFromSearch,
  resolveWorkspaceMode,
  type WorkspaceMode,
  writeSessionWorkspaceMode,
} from './demoWorkspace';

export interface UseWorkspaceModeSyncOptions {
  routerLocation?: Location;
  routerNavigate?: NavigateFunction;
  onEnterLiveMode?: () => void;
}

export interface UseWorkspaceModeSyncResult {
  mode: WorkspaceMode;
  setMode: (nextMode: WorkspaceMode) => void;
}

export function useWorkspaceModeSync({
  routerLocation,
  routerNavigate,
  onEnterLiveMode,
}: UseWorkspaceModeSyncOptions): UseWorkspaceModeSyncResult {
  // Resolve initial mode: explicit ?mode=demo|live overrides sessionStorage; bare routes inherit session mode.
  const [mode, setModeState] = useState<WorkspaceMode>(() => {
    if (routerLocation) {
      return resolveWorkspaceMode(routerLocation.search);
    }
    return typeof window !== 'undefined' ? resolveWorkspaceMode(window.location.search) : 'live';
  });

  const onEnterLiveModeRef = useRef(onEnterLiveMode);
  onEnterLiveModeRef.current = onEnterLiveMode;

  const setMode = useCallback(
    (nextMode: WorkspaceMode) => {
      writeSessionWorkspaceMode(nextMode);
      setModeState(nextMode);
      if (routerLocation && routerNavigate) {
        const currentUrl = `${routerLocation.pathname}${routerLocation.search}${routerLocation.hash}`;
        const nextUrl = buildUrlWithWorkspaceMode(currentUrl, nextMode);
        if (nextUrl !== currentUrl) {
          routerNavigate(nextUrl, { replace: true });
        }
      } else if (typeof window !== 'undefined') {
        const nextUrl = buildUrlWithWorkspaceMode(window.location.href, nextMode);
        const currentUrl = `${window.location.pathname}${window.location.search}${window.location.hash}`;
        if (nextUrl !== currentUrl) {
          window.history.replaceState(window.history.state, '', nextUrl);
        }
      }
      if (nextMode === 'live') {
        onEnterLiveModeRef.current?.();
      }
    },
    [routerLocation, routerNavigate],
  );

  const syncModeFromSearch = useCallback((search: string) => {
    const explicitMode = parseExplicitWorkspaceModeFromSearch(search);
    if (explicitMode === null) {
      return;
    }
    writeSessionWorkspaceMode(explicitMode);
    setModeState((prev) => {
      if (prev === explicitMode) return prev;
      return explicitMode;
    });
    if (explicitMode === 'live') {
      onEnterLiveModeRef.current?.();
    }
  }, []);

  const lastRouterSearchRef = useRef<string | undefined>(routerLocation?.search);

  // Synchronize mode with react-router location changes and keep ?mode=demo on bare links when in demo mode.
  useEffect(() => {
    if (!routerLocation || !routerNavigate) return;
    const searchChanged = lastRouterSearchRef.current !== routerLocation.search;
    lastRouterSearchRef.current = routerLocation.search;

    if (searchChanged) {
      const explicitMode = parseExplicitWorkspaceModeFromSearch(routerLocation.search);
      if (explicitMode !== null) {
        syncModeFromSearch(routerLocation.search);
        return;
      }
    }
    if (mode === 'demo') {
      const currentUrl = `${routerLocation.pathname}${routerLocation.search}${routerLocation.hash}`;
      const nextUrl = buildUrlWithWorkspaceMode(currentUrl, 'demo');
      if (nextUrl !== currentUrl) {
        routerNavigate(nextUrl, { replace: true });
      }
    }
  }, [routerLocation, routerNavigate, mode, syncModeFromSearch]);

  // Keep workspace mode synchronized with browser history navigation (back/forward).
  useEffect(() => {
    if (typeof window === 'undefined') return;
    const handlePopState = () => {
      syncModeFromSearch(window.location.search);
    };
    window.addEventListener('popstate', handlePopState);
    return () => {
      window.removeEventListener('popstate', handlePopState);
    };
  }, [syncModeFromSearch]);

  return { mode, setMode };
}
