import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { AppSettingsProvider } from "@/context/AppSettingsContext";
import { ToastViewport } from "@/components/ui/ToastViewport";
import { UsageDashboard } from "@/components/usage/UsageDashboard";

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      retry: 1,
      refetchOnWindowFocus: false,
      staleTime: 15_000,
    },
  },
});

export default function App() {
  return (
    <QueryClientProvider client={queryClient}>
      <AppSettingsProvider>
        <UsageDashboard />
        <ToastViewport />
      </AppSettingsProvider>
    </QueryClientProvider>
  );
}
