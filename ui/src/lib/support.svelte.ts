// The support page, opened from the sidebar and from Settings > About.
import { api, errorMessage } from "./api";

class Support {
  error = $state<string | null>(null);

  open = async () => {
    this.error = null;
    try {
      await api.openSupportPage();
    } catch (e) {
      this.error = errorMessage(e);
    }
  };
}

export const support = new Support();
