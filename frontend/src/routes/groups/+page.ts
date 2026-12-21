import { listGroups } from '#lib/client/index.ts';
import type { PageLoad } from './$types';
import { loadManaged } from '#lib/k8s.ts';

export const load: PageLoad = ({ fetch, url }) => {
  const groups = listGroups({ fetch }).then(({ data }) => data);
  return {
    admin_group: groups.then((g) => g?.admin_group ?? undefined),
    error: url.searchParams.get('error'),
    groups: groups.then((g) => g?.groups ?? []),
    managed: loadManaged(fetch)
  };
};
