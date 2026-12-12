import { useContext } from 'react';
import { ArkheWorkspaceContext, type ArkheWorkspaceContextValue } from './workspaceTypes';

export function useArkheWorkspace(): ArkheWorkspaceContextValue {
  const ctx = useContext(ArkheWorkspaceContext);
  if (!ctx) {
    throw new Error('useArkheWorkspace deve ser usado dentro de ArkheWorkspaceProvider');
  }
  return ctx;
}
