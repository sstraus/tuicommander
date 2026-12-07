/** Release every acquired resource in reverse order, including after sync throws. */
export async function disposeAll(cleanups) {
  const errors = [];
  while (cleanups.length) {
    try { await cleanups.pop()(); }
    catch (error) { errors.push(error); }
  }
  if (errors.length) throw new AggregateError(errors, `Cleanup failed: ${errors.map(String).join("; ")}`);
}
