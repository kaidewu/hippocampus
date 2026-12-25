import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { RouterProvider } from "@tanstack/react-router";
import { PrivacyScreen } from "./components/PrivacyScreen";
import type { AppRouter } from "./router";

/** The shield sits beside the router, so a pending or failed route never removes it. */
export function App({ queryClient, router }: { queryClient: QueryClient; router: AppRouter }) {
  return (
    <QueryClientProvider client={queryClient}>
      <RouterProvider router={router} />
      <PrivacyScreen queryClient={queryClient} router={router} />
    </QueryClientProvider>
  );
}
