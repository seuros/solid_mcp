# frozen_string_literal: true

class WhoamiTool < ActionMCP::Tool
  tool_name "whoami"
  description "Names the caller Rails authenticated"

  def perform
    render text: ActionMCP::Current.user&.id.to_s
  end
end
