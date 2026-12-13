import { createContext, useContext } from "react";

/**
 * The moment a view of the past shows (an opened timeline entry): replies and
 * resolving that came after it are shown greyed out, as "later".
 */
export const AsOf = createContext<number | null>(null);

export const useAsOf = () => useContext(AsOf);

/** Whether something at `at` came after the moment shown. */
export const isLater = (asOf: number | null, at: number | null) => asOf !== null && at !== null && at > asOf;

/**
 * When a comment's code changed after it, by comment: its time and the commit
 * that did it ("07:11 in f760c47"), shown on its thread in a view of the past.
 */
export const CodeChanges = createContext<Map<string, { at: number; label: string }>>(new Map());

export const useCodeChanges = () => useContext(CodeChanges);
