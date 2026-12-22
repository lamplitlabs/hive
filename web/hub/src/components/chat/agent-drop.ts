// Send just the files: the agent already has the owner's job. Validate the
// entire batch before uploading so it never receives a partial update.
export async function sendDrop<T>(
  files: File[],
  limits: { count: number; bytes: number },
  upload: (file: File) => Promise<{ name: string }>,
  send: (names: string[]) => Promise<T>,
): Promise<T> {
  if (!files.length) throw new Error("Choose one or more files.");
  if (files.length > limits.count) throw new Error(`Add up to ${limits.count} files at a time.`);
  for (const file of files) {
    if (!file.size) throw new Error(`${file.name} is empty. Choose a file with data.`);
    if (file.size > limits.bytes) throw new Error(`${file.name} exceeds the ${limits.bytes / 1048576} MB limit.`);
  }
  const names = [];
  for (const file of files) names.push((await upload(file)).name);
  return send(names);
}
