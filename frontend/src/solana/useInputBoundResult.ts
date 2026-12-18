import { useCallback, useState } from 'react';

interface BoundResult<T> {
  key: string;
  value: T;
}

/**
 * Binds an asynchronous verification or submission verdict to a serialized
 * input fingerprint. Whenever `inputKey` diverges from the key recorded when
 * the verdict was stored, the hook synchronously returns `null` without extra
 * `useEffect` reset renders.
 */
export function useInputBoundResult<T>(inputKey: string): [T | null, (value: T | null) => void] {
  const [stored, setStored] = useState<BoundResult<T> | null>(null);

  const setResult = useCallback(
    (value: T | null) => {
      if (value === null) {
        setStored(null);
        return;
      }
      setStored({ key: inputKey, value });
    },
    [inputKey],
  );

  const current = stored !== null && stored.key === inputKey ? stored.value : null;
  return [current, setResult];
}
