"use client";

import { useEffect, useState } from "react";

// A value as it stood once it stopped changing for `ms`: what is typed into
// a search box, before it becomes a request. The first value is given at
// once; every later one waits out the pause.
export function useDebounced<T>(value: T, ms = 250): T {
  const [late, setLate] = useState(value);
  useEffect(() => {
    const id = setTimeout(() => setLate(value), ms);
    return () => clearTimeout(id);
  }, [value, ms]);
  return late;
}
