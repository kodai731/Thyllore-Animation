// Stands in for the R2 binding under local workerd: objects become files of a disk service.
export default function makeLocalBucket(env) {
  return {
    async put(key, value) {
      const response = await env.storage.fetch(`http://storage/${key}`, {
        method: "PUT",
        body: value,
      });
      if (!response.ok) {
        throw new Error(`local bucket put failed: HTTP ${response.status}`);
      }
    },
  };
}
