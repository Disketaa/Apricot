export async function importPhotosInOrder<Input, Result>(
  inputs: readonly Input[],
  importOne: (input: Input) => Promise<Result>,
  onReady: (result: Result, remaining: number) => void,
  onError: (input: Input, error: unknown, remaining: number) => void
): Promise<number> {
  let imported = 0;
  for (const [index, input] of inputs.entries()) {
    const remaining = inputs.length - index - 1;
    let result: Result;
    try {
      result = await importOne(input);
    } catch (error) {
      onError(input, error, remaining);
      continue;
    }
    imported++;
    onReady(result, remaining);
  }
  return imported;
}
