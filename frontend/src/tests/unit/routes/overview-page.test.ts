import { describe, expect, it } from 'vitest';
import { render, screen } from '@testing-library/svelte';
import Page from '#routes/+page.svelte';
import { load } from '#routes/+page.ts';
import { Permission } from '#lib/permissions.svelte.ts';
import { jsonFetch, runLoad } from '#test_helpers/load.ts';

const pr = async <T>(v: T) => Promise.resolve(v);
const user = (permissions: string[], totpEnabled = false) => ({
  email: 'a@b.com',
  name: 'Ada',
  permissions,
  totp_enabled: totpEnabled,
  uuid: 'u1'
});
const note = (id: string, isOwner: boolean, lastUpdated: string) => ({
  can_edit: true,
  id,
  is_owner: isOwner,
  last_updated: lastUpdated,
  owner: { id: 'o1', name: 'Owner' },
  preview: '',
  shared_with: [],
  title: `Note ${id}`
});

// eslint-disable-next-line @typescript-eslint/no-explicit-any
const r = (data: unknown) => render(Page, { data } as any);

describe('overview page', () => {
  it('greets the user and lists the 3 newest owned and shared notes', async () => {
    r({
      apod: pr(undefined),
      notes: pr([
        note('a', true, '2024-01-01T00:00:00Z'),
        note('b', true, '2024-01-04T00:00:00Z'),
        note('c', true, '2024-01-03T00:00:00Z'),
        note('d', true, '2024-01-02T00:00:00Z'),
        note('s', false, '2024-01-01T00:00:00Z')
      ]),
      passkeys: pr([{ name: 'key' }]),
      sessions: pr([]),
      user: pr(user([], true))
    });

    expect(await screen.findByText('Welcome back, Ada')).toBeInTheDocument();
    const titles = screen
      .getAllByText(/^Note [a-z]$/)
      .map((el) => el.textContent);
    expect(titles).toEqual(['Note b', 'Note c', 'Note d', 'Note s']);
    expect(screen.getByText(/by Owner/)).toBeInTheDocument();
    // Passkey present and TOTP on: no security nudge, apod card hidden.
    expect(screen.queryByText(/2FA|passkey/)).toBeNull();
    expect(screen.queryByText('Picture of the day')).toBeNull();
  });

  it('shows empty states and the combined security nudge', async () => {
    r({
      apod: pr(undefined),
      notes: pr([]),
      passkeys: pr([]),
      sessions: pr([]),
      user: pr(user([]))
    });

    expect(await screen.findByText('No notes yet')).toBeInTheDocument();
    expect(
      screen.getByText('No notes shared with you yet')
    ).toBeInTheDocument();
    expect(
      await screen.findByText(
        'Add a passkey or enable 2FA to secure your account.'
      )
    ).toBeInTheDocument();
  });
});

describe('overview load', () => {
  const apod = {
    date: '2024-01-02',
    title: 'Galaxy',
    user: { id: 'u', name: 'U' }
  };

  it('loads the daily apod when the user may list apods', async () => {
    const result = await runLoad(load, {
      fetch: jsonFetch(apod),
      parent: async () => ({ user: pr(user([Permission.APOD_LIST])) })
    });
    await expect(result.apod).resolves.toEqual(apod);
  });

  it('skips the apod without the permission', async () => {
    const result = await runLoad(load, {
      fetch: jsonFetch(apod),
      parent: async () => ({ user: pr(user([])) })
    });
    await expect(result.apod).resolves.toBeUndefined();
  });

  it('swallows a rejected parent so SSR does not crash', async () => {
    const result = await runLoad(load, {
      fetch: jsonFetch([]),
      parent: async () => Promise.reject(new Error('redirect'))
    });
    await expect(result.apod).resolves.toBeUndefined();
  });
});
