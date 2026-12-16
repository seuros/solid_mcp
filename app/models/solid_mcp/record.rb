# frozen_string_literal: true

module SolidMCP
  class Record < ActiveRecord::Base
    self.abstract_class = true

    connects_to(**SolidMCP.configuration.connects_to) if SolidMCP.configuration.connects_to
  end
end
