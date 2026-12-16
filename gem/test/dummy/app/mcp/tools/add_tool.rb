# frozen_string_literal: true

class AddTool < ActionMCP::Tool
  tool_name "add"
  description "Adds two numbers"

  property :x, type: "number", required: true
  property :y, type: "number", required: true

  def perform
    render text: (x + y).to_s
  end
end
