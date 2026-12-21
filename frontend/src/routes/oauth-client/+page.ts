import { listOauthClients } from '#lib/client/index.ts';
import type { PageLoad } from './$types';
import { loadManaged } from '#lib/k8s.ts';

export const load: PageLoad = ({ fetch, url }) => {
  const clients = listOauthClients({ fetch }).then(({ data }) => data);
  return {
    clients,
    error: url.searchParams.get('error'),
    managed: loadManaged(fetch)
  };
};
