import {
  getDailyRandomApod,
  listNotes,
  listPasskeys,
  listSessions
} from '#lib/client/index.ts';
import { Permission } from '#lib/permissions.svelte.ts';
import type { PageLoad } from './$types';

export const load: PageLoad = ({ fetch, parent }) => ({
  // Only users with APOD_LIST get the card; undefined = hidden or none selected (410).
  apod: parent()
    .then(async ({ user }) => {
      if (!(await user).permissions.includes(Permission.APOD_LIST)) {
        return undefined;
      }
      const { data } = await getDailyRandomApod({ fetch });
      return data ?? undefined;
    })
    // Rejects on auth redirect via parent(); unhandled, it crashes the SSR server.
    .catch(() => undefined),
  notes: listNotes({ fetch }).then(({ data }) => data ?? []),
  passkeys: listPasskeys({ fetch }).then(({ data }) => data ?? []),
  sessions: listSessions({ fetch }).then(({ data }) => data ?? [])
});
