import { listOAuthScopes } from '#lib/client/index.ts';
import type { PageLoad } from './$types';
import { loadManaged } from '#lib/k8s.ts';

export const load: PageLoad = ({ fetch, url }) => {
  const scopes = listOAuthScopes({ fetch }).then(({ data }) => data);
  return {
    error: url.searchParams.get('error'),
    managed: loadManaged(fetch),
    scopes
  };
};
