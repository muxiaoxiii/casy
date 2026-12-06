import { useCallback, useEffect, useState } from "react";

const VM_PREFIX = "casy-vm:v1:";

export function loadViewMemory<T>(key: string, fallback: T): T {
  if (typeof window === "undefined") return fallback;
  try {
    const raw = window.localStorage.getItem(`${VM_PREFIX}${key}`);
    if (!raw) return fallback;
    const parsed = JSON.parse(raw) as unknown;
    if (
      fallback !== null &&
      typeof fallback === "object" &&
      !Array.isArray(fallback) &&
      parsed !== null &&
      typeof parsed === "object" &&
      !Array.isArray(parsed)
    ) {
      return { ...fallback, ...(parsed as Partial<T>) };
    }
    return parsed as T;
  } catch {
    return fallback;
  }
}

export function saveViewMemory<T>(key: string, value: T): void {
  if (typeof window === "undefined") return;
  try {
    window.localStorage.setItem(`${VM_PREFIX}${key}`, JSON.stringify(value));
  } catch {
    // Ignore storage quota errors cleanly
  }
}

export function useViewMemory<T>(key: string, initialValue: T): [T, React.Dispatch<React.SetStateAction<T>>] {
  const [state, setState] = useState<T>(() => loadViewMemory(key, initialValue));

  useEffect(() => {
    saveViewMemory(key, state);
  }, [key, state]);

  const setPersisted = useCallback((next: React.SetStateAction<T>) => {
    setState(next);
  }, []);

  return [state, setPersisted];
}
