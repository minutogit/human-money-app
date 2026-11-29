import { describe, expect, it } from 'vitest';
import { formatSyncHostLabel } from '../syncUrl';

describe('formatSyncHostLabel', () => {
    it('preserves explicit non-default ports so same-host sync instances stay distinguishable', () => {
        expect(formatSyncHostLabel('http://127.0.0.1:18081/sync.php')).toBe('127.0.0.1:18081');
        expect(formatSyncHostLabel('http://127.0.0.1:18082/sync.php')).toBe('127.0.0.1:18082');
    });

    it('omits default protocol ports and handles IPv6 hosts and invalid fallback strings', () => {
        expect(formatSyncHostLabel('https://sync.example.org:443/drop')).toBe('sync.example.org');
        expect(formatSyncHostLabel('http://[::1]:18081/sync')).toBe('[::1]:18081');
        expect(formatSyncHostLabel('  not-a-valid-url  ')).toBe('not-a-valid-url');
        expect(formatSyncHostLabel('')).toBe('');
    });
});
