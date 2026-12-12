import { useOutletContext } from 'react-router-dom';

export interface AppShellContextValue {
  operatorAvatarUrl: string;
  setOperatorAvatarUrl: (url: string) => void;
}

export const DEFAULT_OPERATOR_AVATAR_URL = 'https://i.pravatar.cc/150?u=alice';

export function useAppShell(): AppShellContextValue {
  return useOutletContext<AppShellContextValue>();
}
