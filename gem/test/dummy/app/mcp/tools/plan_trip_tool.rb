# frozen_string_literal: true

class PlanTripTool < ActionMCP::Tool
  tool_name "plan_trip"
  description "Plans a trip, asking where to"

  asks_for_input!

  def perform
    destination = request_input!(
      prompt: "Where to?",
      requested_schema: { type: "object", properties: { city: { type: "string" } }, required: [ "city" ] }
    )
    return render(text: "Trip cancelled") unless destination[:action] == "accept"

    render text: "Trip to #{destination[:content][:city]}"
  end
end
