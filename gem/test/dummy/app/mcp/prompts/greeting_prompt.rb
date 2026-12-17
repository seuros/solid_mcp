# frozen_string_literal: true

class GreetingPrompt < ActionMCP::Prompt
  prompt_name "greeting"
  description "Greets someone by name"

  argument :name, description: "Who to greet", required: true, enum: %w[Ada Alan Grace]

  def perform
    render text: "Greet #{name}"
  end
end
