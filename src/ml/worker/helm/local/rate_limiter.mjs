// Stands in for the Rate Limiting binding under local workerd: one fixed window per key.
const windows = new Map();

export default function makeLocalRateLimiter(env) {
  return {
    async limit({ key }) {
      const now = Date.now();
      const current = windows.get(key);
      const window = current !== undefined && now < current.endsAt
        ? current
        : { endsAt: now + env.periodSeconds * 1000, count: 0 };

      window.count += 1;
      windows.set(key, window);
      return { success: window.count <= env.limit };
    },
  };
}
